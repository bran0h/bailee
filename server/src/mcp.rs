//! Model Context Protocol server (Streamable HTTP transport, stateless, JSON
//! responses) at `/mcp`, so AI agents can read and act on caught mail.
//!
//! `claude mcp add --transport http bailee http://localhost:8025/mcp`

use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Map, Value, json};

use crate::{
    extract,
    http::{AppState, bodies, message_value},
    linkcheck, relay,
    store::{Filter, Summary},
};

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const DEFAULT_PROTOCOL: &str = "2025-06-18";
const MAX_TEXT: usize = 20_000;

const INSTRUCTIONS: &str = "bailee is a development mail catcher: apps send email to its SMTP \
server and it keeps every message instead of delivering it. Typical flow for testing an email \
feature: note the current time, trigger the email in the app, then call wait_for_message with \
`to` and `since` set to that time, and use extract_links or extract_codes to continue the flow \
(e.g. open the confirmation link). get_server_info tells you the SMTP address the app must use.";

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/mcp",
        // No server-initiated stream and no sessions: GET and DELETE are not offered.
        post(handle)
            .get(|| async { StatusCode::METHOD_NOT_ALLOWED })
            .delete(|| async { StatusCode::METHOD_NOT_ALLOWED }),
    )
}

/// Reject cross-site requests from browsers (DNS rebinding protection): an
/// Origin, when present, must be a loopback host or the host being served.
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let origin_host = origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .trim_end_matches('/');
    let bare = |h: &str| -> String {
        if let Some(rest) = h.strip_prefix('[') {
            return rest.split(']').next().unwrap_or_default().to_owned();
        }
        h.rsplit_once(':').map_or(h, |(host, _)| host).to_owned()
    };
    let o = bare(origin_host);
    if matches!(o.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return true;
    }
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| host.eq_ignore_ascii_case(origin_host))
}

async fn handle(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !origin_allowed(&headers) {
        return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    let reply = match body {
        Value::Array(batch) => {
            let mut out = Vec::new();
            for msg in batch {
                if let Some(r) = dispatch(&s, msg).await {
                    out.push(r);
                }
            }
            (!out.is_empty()).then_some(Value::Array(out))
        }
        msg => dispatch(&s, msg).await,
    };
    match reply {
        Some(v) => Json(v).into_response(),
        // Notifications and responses get no body.
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub async fn dispatch(s: &AppState, msg: Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "invalid request"));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A response from the client (we never send requests); nothing to do.
        return id.map(|id| rpc_error(id, -32600, "invalid request"));
    };
    let id = id?; // notification
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    let result = match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            let version = requested
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(DEFAULT_PROTOCOL);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "bailee", "title": "bailee mail catcher", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(rpc_error(id, -32602, "missing tool name"));
            };
            if !tools().iter().any(|t| t["name"] == name) {
                return Some(rpc_error(id, -32602, &format!("unknown tool: {name}")));
            }
            let args = params
                .get("arguments")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            match call(s, name, &args).await {
                Ok(v) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
                    "isError": false,
                }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            }
        }
        _ => {
            return Some(rpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            ));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn filter_props() -> Value {
    json!({
        "to": { "type": "string", "description": "Recipient address (exact when it contains @, otherwise substring)" },
        "from": { "type": "string", "description": "Sender address or name, substring" },
        "subject": { "type": "string", "description": "Subject, substring" },
        "query": { "type": "string", "description": "Free-text search over subject, addresses and body preview" },
        "project": { "type": "string", "description": "Value of the X-Bailee-Project header" },
        "since": { "type": "string", "description": "Only messages received at or after this time (RFC 3339, or epoch milliseconds)" },
    })
}

fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(b), Value::Object(e)) = (base.as_object_mut(), extra) {
        b.extend(e);
    }
    base
}

fn id_prop() -> Value {
    json!({ "id": { "type": "string", "description": "Message id" } })
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    annotations: Value,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required },
        "annotations": annotations,
    })
}

fn tools() -> Vec<Value> {
    let ro = json!({ "readOnlyHint": true, "openWorldHint": false });
    vec![
        tool(
            "get_server_info",
            "Server info",
            "SMTP address apps must send to, message counts, persistence and configured release relays.",
            json!({}),
            &[],
            ro.clone(),
        ),
        tool(
            "list_messages",
            "List messages",
            "List caught messages, newest first, with optional filters.",
            with(
                filter_props(),
                json!({
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Default 20" },
                    "offset": { "type": "integer", "minimum": 0 },
                }),
            ),
            &[],
            ro.clone(),
        ),
        tool(
            "wait_for_message",
            "Wait for a message",
            "Return the newest message matching the filters, waiting until one arrives. \
             Set `since` to when you triggered the email so older messages don't match.",
            with(
                filter_props(),
                json!({ "timeout_seconds": { "type": "number", "minimum": 0, "maximum": 120, "description": "Default 30" } }),
            ),
            &[],
            ro.clone(),
        ),
        tool(
            "get_message",
            "Get a message",
            "A message's envelope, headers, plain-text body and attachments. Set include_html for the HTML source.",
            with(
                id_prop(),
                json!({ "include_html": { "type": "boolean", "description": "Also return the HTML body source" } }),
            ),
            &["id"],
            ro.clone(),
        ),
        tool(
            "get_raw_message",
            "Get raw source",
            "The raw RFC 5322 source of a message (truncated to 100,000 characters).",
            id_prop(),
            &["id"],
            ro.clone(),
        ),
        tool(
            "extract_links",
            "Extract links",
            "Links (with anchor text) and images (with alt text) from a message's HTML and text bodies.",
            id_prop(),
            &["id"],
            ro.clone(),
        ),
        tool(
            "extract_codes",
            "Extract codes",
            "Find verification codes (4–8 digit numbers) in a message, or matches of a custom regex with capture groups.",
            with(
                id_prop(),
                json!({ "pattern": { "type": "string", "description": "Regex (Rust syntax); default finds 4–8 digit numbers" } }),
            ),
            &["id"],
            ro.clone(),
        ),
        tool(
            "check_links",
            "Check links",
            "Request every http(s) link and image in a message and report which are broken.",
            id_prop(),
            &["id"],
            json!({ "readOnlyHint": true, "openWorldHint": true }),
        ),
        tool(
            "check_deliverability",
            "Check deliverability",
            "Verify the message's DKIM signatures (looks up the public keys in DNS) and compute a \
             heuristic spam score (SpamAssassin-style rules; 5.0 or more is likely spam), with the \
             rules that matched and how to fix them.",
            id_prop(),
            &["id"],
            json!({ "readOnlyHint": true, "openWorldHint": true }),
        ),
        tool(
            "list_mailboxes",
            "List mailboxes",
            "Message and unread counts per recipient and per X-Bailee-Project.",
            json!({}),
            &[],
            ro,
        ),
        tool(
            "mark_read",
            "Mark read or unread",
            "Mark messages as read (default) or unread.",
            json!({
                "ids": { "type": "array", "items": { "type": "string" } },
                "read": { "type": "boolean", "description": "Default true" },
            }),
            &["ids"],
            json!({ "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }),
        ),
        tool(
            "delete_messages",
            "Delete messages",
            "Delete the given messages, or every message with all=true.",
            json!({
                "ids": { "type": "array", "items": { "type": "string" } },
                "all": { "type": "boolean" },
            }),
            &[],
            json!({ "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false }),
        ),
        tool(
            "release_message",
            "Release to a real inbox",
            "Send a caught message through a configured upstream SMTP relay to real recipients.",
            with(
                id_prop(),
                json!({
                    "relay": { "type": "string", "description": "Relay name; optional when exactly one is configured" },
                    "to": { "type": "array", "items": { "type": "string" }, "description": "Recipients; default is the relay's default or the original recipients" },
                }),
            ),
            &["id"],
            json!({ "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true }),
        ),
    ]
}

/// A string argument; numbers are accepted too (e.g. epoch-millis `since`).
fn str_arg(args: &Map<String, Value>, key: &str) -> Option<String> {
    match args.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn filter(args: &Map<String, Value>) -> Filter {
    Filter {
        q: str_arg(args, "query"),
        to: str_arg(args, "to"),
        from: str_arg(args, "from"),
        subject: str_arg(args, "subject"),
        project: str_arg(args, "project"),
        since: str_arg(args, "since"),
        ..Default::default()
    }
}

fn compact(s: &Summary) -> Value {
    let addr = |m: &crate::mail::Mailbox| match (&m.name, &m.address) {
        (Some(n), Some(a)) => format!("{n} <{a}>"),
        (_, Some(a)) => a.clone(),
        (Some(n), None) => n.clone(),
        _ => String::new(),
    };
    json!({
        "id": s.id,
        "received_at": s.received_at,
        "from": s.from.first().map(addr).unwrap_or_else(|| s.envelope_from.clone()),
        "to": if s.to.is_empty() { s.envelope_to.clone() } else { s.to.iter().map(addr).collect() },
        "subject": s.subject,
        "snippet": s.snippet,
        "read": s.read,
        "attachments": s.attachments,
        "project": s.project,
    })
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!(
            "{}\n… [truncated, {} more characters]",
            &text[..i],
            text[i..].chars().count()
        ),
        None => text.to_owned(),
    }
}

fn id_arg(args: &Map<String, Value>) -> Result<String, String> {
    str_arg(args, "id").ok_or_else(|| "missing `id`".to_owned())
}

fn ids_arg(args: &Map<String, Value>) -> Vec<String> {
    args.get("ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn not_found(id: &str) -> String {
    format!("no message with id {id}")
}

fn full_message(summary: Summary, raw: &[u8], include_html: bool) -> Value {
    let mut v = message_value(summary, raw);
    if let Some(obj) = v.as_object_mut() {
        if let Some(Value::String(t)) = obj.get("text") {
            let t = truncate(t, MAX_TEXT);
            obj.insert("text".into(), Value::String(t));
        }
        if include_html {
            let html = bodies(raw)
                .and_then(|(h, _)| h)
                .map(|h| truncate(&h, 50_000));
            obj.insert("html".into(), json!(html));
        }
    }
    v
}

async fn call(s: &AppState, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
    match name {
        "get_server_info" => Ok(json!({
            "smtp": s.smtp_addr,
            "smtps": s.smtps_addr,
            "starttls": s.starttls,
            "messages": s.store.count(),
            "max_messages": s.store.max(),
            "persistent": s.store.persistent(),
            "relays": s.relays.list(),
            "version": env!("CARGO_PKG_VERSION"),
        })),
        "list_messages" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 200) as usize;
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let page = s.store.list(&filter(args), offset, limit);
            Ok(json!({
                "total": page.total,
                "unread": page.unread,
                "messages": page.items.iter().map(compact).collect::<Vec<_>>(),
            }))
        }
        "wait_for_message" => {
            let secs = args
                .get("timeout_seconds")
                .and_then(Value::as_f64)
                .unwrap_or(30.0)
                .clamp(0.0, 120.0);
            let f = filter(args);
            match s.store.wait_latest(&f, Duration::from_secs_f64(secs)).await {
                Some((summary, raw)) => Ok(full_message(summary, &raw, false)),
                None => Err(format!("no matching message arrived within {secs} seconds")),
            }
        }
        "get_message" => {
            let id = id_arg(args)?;
            let (summary, raw) = s.store.get(&id).ok_or_else(|| not_found(&id))?;
            let html = args
                .get("include_html")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(full_message(summary, &raw, html))
        }
        "get_raw_message" => {
            let id = id_arg(args)?;
            let raw = s.store.raw(&id).ok_or_else(|| not_found(&id))?;
            Ok(Value::String(truncate(
                &String::from_utf8_lossy(&raw),
                100_000,
            )))
        }
        "extract_links" => {
            let id = id_arg(args)?;
            let raw = s.store.raw(&id).ok_or_else(|| not_found(&id))?;
            let (html, text) = bodies(&raw).unwrap_or_default();
            Ok(json!(extract::resources(html.as_deref(), text.as_deref())))
        }
        "extract_codes" => {
            let id = id_arg(args)?;
            let raw = s.store.raw(&id).ok_or_else(|| not_found(&id))?;
            let (_, text) = bodies(&raw).unwrap_or_default();
            let found = extract::matches(
                text.as_deref().unwrap_or_default(),
                str_arg(args, "pattern").as_deref(),
            )
            .map_err(|e| format!("invalid pattern: {e}"))?;
            Ok(json!({ "first": found.first().map(|m| &m.whole), "matches": found }))
        }
        "check_links" => {
            let id = id_arg(args)?;
            let raw = s.store.raw(&id).ok_or_else(|| not_found(&id))?;
            let (html, text) = bodies(&raw).unwrap_or_default();
            let checked =
                linkcheck::check(extract::resources(html.as_deref(), text.as_deref())).await;
            Ok(json!(checked))
        }
        "check_deliverability" => {
            let id = id_arg(args)?;
            let raw = s.store.raw(&id).ok_or_else(|| not_found(&id))?;
            Ok(json!(crate::deliverability::check(&raw).await))
        }
        "list_mailboxes" => Ok(json!(s.store.mailboxes())),
        "mark_read" => {
            let read = args.get("read").and_then(Value::as_bool).unwrap_or(true);
            let changed = s.store.set_read_many(&ids_arg(args), read);
            Ok(json!({ "changed": changed.len() }))
        }
        "delete_messages" => {
            if args.get("all").and_then(Value::as_bool) == Some(true) {
                let n = s.store.count();
                s.store.clear();
                return Ok(json!({ "deleted": n }));
            }
            let ids = ids_arg(args);
            if ids.is_empty() {
                return Err("pass `ids`, or `all: true` to delete every message".into());
            }
            Ok(json!({ "deleted": s.store.delete_many(&ids).len() }))
        }
        "release_message" => {
            let id = id_arg(args)?;
            let (summary, raw) = s.store.get(&id).ok_or_else(|| not_found(&id))?;
            let relays = s.relays.list();
            let name =
                match str_arg(args, "relay") {
                    Some(n) => n,
                    None if relays.len() == 1 => relays[0].name.clone(),
                    None if relays.is_empty() => return Err(
                        "no relays are configured (start bailee with --relay-config or --relay)"
                            .into(),
                    ),
                    None => {
                        let names: Vec<_> = relays.iter().map(|r| r.name.as_str()).collect();
                        return Err(format!("pass `relay`, one of: {}", names.join(", ")));
                    }
                };
            let cfg = s
                .relays
                .get(&name)
                .ok_or_else(|| format!("unknown relay: {name}"))?;
            let to: Vec<String> = args
                .get("to")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let sent = relay::release(cfg, &summary.envelope_from, &summary.envelope_to, &to, &raw)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "released": true, "relay": name, "to": sent }))
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        relay::Relays,
        store::{Envelope, Store},
    };

    fn state() -> AppState {
        AppState {
            store: Arc::new(Store::new(100, None).unwrap()),
            relays: Arc::new(Relays::load(None, &[], false).unwrap()),
            smtp_addr: "127.0.0.1:1025".into(),
            smtps_addr: None,
            starttls: false,
            tls_cert_pem: None,
        }
    }

    fn insert(s: &AppState, to: &str, subject: &str, body: &str) -> String {
        let raw =
            format!("From: App <app@x.test>\r\nTo: {to}\r\nSubject: {subject}\r\n\r\n{body}\r\n");
        s.store.insert(
            Envelope {
                from: "app@x.test".into(),
                to: vec![to.into()],
                helo: "test".into(),
            },
            raw.into_bytes().into(),
        )
    }

    async fn call_tool(s: &AppState, name: &str, args: Value) -> Value {
        let req = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } });
        dispatch(s, req).await.unwrap()["result"].clone()
    }

    fn text(result: &Value) -> Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn initialize_and_list_tools() {
        let s = state();
        let init = dispatch(&s, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }))
            .await
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "bailee");

        let unknown = dispatch(&s, json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "1999-01-01" } }))
            .await
            .unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], DEFAULT_PROTOCOL);

        assert!(
            dispatch(
                &s,
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
            )
            .await
            .is_none()
        );

        let list = dispatch(
            &s,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        )
        .await
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "wait_for_message"));
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));

        let missing = dispatch(&s, json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" }))
            .await
            .unwrap();
        assert_eq!(missing["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn tools_work_end_to_end() {
        let s = state();
        let id = insert(
            &s,
            "jane@x.test",
            "Your code",
            "Code: 482913 https://x.test/confirm",
        );

        let list = text(&call_tool(&s, "list_messages", json!({ "to": "jane@x.test" })).await);
        assert_eq!(list["total"], 1);
        assert_eq!(list["messages"][0]["subject"], "Your code");

        let codes = text(&call_tool(&s, "extract_codes", json!({ "id": id })).await);
        assert_eq!(codes["first"], "482913");

        let links = text(&call_tool(&s, "extract_links", json!({ "id": id })).await);
        assert_eq!(links[0]["url"], "https://x.test/confirm");

        // wait_for_message returns a message that arrives while waiting.
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            call_tool(
                &s2,
                "wait_for_message",
                json!({ "to": "bob@x.test", "timeout_seconds": 5 }),
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        insert(&s, "bob@x.test", "Later", "hi");
        let got = waiter.await.unwrap();
        assert_eq!(got["isError"], false);
        assert_eq!(text(&got)["subject"], "Later");

        let none = call_tool(
            &s,
            "wait_for_message",
            json!({ "to": "nobody@x.test", "timeout_seconds": 0 }),
        )
        .await;
        assert_eq!(none["isError"], true);

        let release = call_tool(&s, "release_message", json!({ "id": id })).await;
        assert_eq!(release["isError"], true);

        let del = text(&call_tool(&s, "delete_messages", json!({ "all": true })).await);
        assert_eq!(del["deleted"], 2);
        assert_eq!(s.store.count(), 0);
    }

    #[test]
    fn origin_check() {
        let h = |origin: &str, host: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::ORIGIN, origin.parse().unwrap());
            m.insert(header::HOST, host.parse().unwrap());
            origin_allowed(&m)
        };
        assert!(h("http://localhost:3000", "localhost:8025"));
        assert!(h("http://127.0.0.1:8025", "127.0.0.1:8025"));
        assert!(h("http://[::1]:8025", "[::1]:8025"));
        assert!(h("https://mail.dev.test", "mail.dev.test"));
        assert!(!h("https://evil.test", "localhost:8025"));
        assert!(origin_allowed(&HeaderMap::new()));
    }
}
