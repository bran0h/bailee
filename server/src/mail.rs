//! MIME parsing helpers built on top of `mail-parser`.

use mail_parser::{Address, HeaderValue, Message, MessageParser, MimeHeaders};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Mailbox {
    pub name: Option<String>,
    pub address: Option<String>,
}

impl Mailbox {
    fn search_text(&self) -> String {
        format!(
            "{} {}",
            self.name.as_deref().unwrap_or_default(),
            self.address.as_deref().unwrap_or_default()
        )
    }
}

/// Data extracted once, when a message is received.
pub struct Overview {
    pub project: Option<String>,
    pub subject: Option<String>,
    pub from: Vec<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub date: Option<String>,
    pub snippet: String,
    pub has_html: bool,
    pub has_text: bool,
    pub attachments: usize,
}

impl Overview {
    pub fn search_text(&self) -> String {
        let mut s = String::with_capacity(256);
        s.push_str(self.subject.as_deref().unwrap_or_default());
        for m in self.from.iter().chain(&self.to).chain(&self.cc) {
            s.push(' ');
            s.push_str(&m.search_text());
        }
        s.push(' ');
        s.push_str(&self.snippet);
        s.to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_only_message_has_no_text_part() {
        let raw = b"Subject: x\r\nContent-Type: text/html\r\n\r\n<p>hi</p>\r\n";
        let o = overview(raw);
        assert!(o.has_html);
        assert!(!o.has_text);
        assert_eq!(o.snippet, "hi");
    }

    #[test]
    fn alternative_message_has_both() {
        let raw = b"Subject: x\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>hi</p>\r\n--b--\r\n";
        let o = overview(raw);
        assert!(o.has_html && o.has_text);
    }
}

#[derive(Debug, Serialize)]
pub struct HeaderLine {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Serialize)]
pub struct Attachment {
    pub index: usize,
    pub filename: Option<String>,
    pub content_type: String,
    pub size: usize,
    pub content_id: Option<String>,
    pub inline: bool,
    /// An attached email (message/rfc822 or .eml) that can be opened.
    pub is_message: bool,
}

#[derive(Debug, Serialize)]
pub struct Body {
    pub headers: Vec<HeaderLine>,
    pub text: Option<String>,
    pub has_html: bool,
    pub attachments: Vec<Attachment>,
}

pub fn parse(raw: &[u8]) -> Option<Message<'_>> {
    MessageParser::default().parse(raw)
}

pub fn mailboxes(addr: Option<&Address>) -> Vec<Mailbox> {
    addr.map(|a| {
        a.iter()
            .map(|x| Mailbox {
                name: x.name().map(str::to_owned),
                address: x.address().map(str::to_owned),
            })
            .collect()
    })
    .unwrap_or_default()
}

pub fn overview(raw: &[u8]) -> Overview {
    let Some(msg) = parse(raw) else {
        return Overview {
            project: None,
            subject: None,
            from: vec![],
            to: vec![],
            cc: vec![],
            date: None,
            snippet: String::new(),
            has_html: false,
            has_text: false,
            attachments: 0,
        };
    };

    let has_html = msg
        .html_body
        .iter()
        .any(|&i| msg.parts.get(i as usize).is_some_and(|p| p.is_text_html()));
    // mail-parser lists an HTML part under text_body when there is no
    // text/plain alternative, so only count real plain-text parts.
    let has_text = msg.text_body.iter().any(|&i| {
        msg.parts
            .get(i as usize)
            .is_some_and(|p| p.is_text() && !p.is_text_html())
    });
    let snippet = msg
        .body_text(0)
        .map(|t| make_snippet(&t, 220))
        .unwrap_or_default();

    Overview {
        project: msg
            .header_raw("X-Bailee-Project")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty()),
        subject: msg.subject().map(str::to_owned),
        from: mailboxes(msg.from()),
        to: mailboxes(msg.to()),
        cc: mailboxes(msg.cc()),
        date: msg.date().map(|d| d.to_rfc3339()),
        snippet,
        has_html,
        has_text,
        attachments: msg.attachments().count(),
    }
}

fn make_snippet(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(max_chars + 4);
    let mut count = 0;
    for word in text.split_whitespace() {
        if count > 0 {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count >= max_chars {
                out.push('…');
                return out;
            }
            out.push(c);
            count += 1;
        }
    }
    out
}

fn header_value_text(raw: &[u8], h: &mail_parser::Header) -> String {
    match &h.value {
        HeaderValue::Text(t) => t.to_string(),
        HeaderValue::TextList(l) => l.join(", "),
        HeaderValue::Address(a) => a
            .iter()
            .map(|x| match (x.name(), x.address()) {
                (Some(n), Some(e)) => format!("{n} <{e}>"),
                (None, Some(e)) => e.to_owned(),
                (Some(n), None) => n.to_owned(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => {
            let start = h.offset_start as usize;
            let end = (h.offset_end as usize).min(raw.len());
            let v = String::from_utf8_lossy(raw.get(start..end).unwrap_or_default());
            // unfold continuation lines
            v.split(['\r', '\n'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

pub fn body(raw: &[u8]) -> Body {
    let Some(msg) = parse(raw) else {
        return Body {
            headers: vec![],
            text: Some(String::from_utf8_lossy(raw).into_owned()),
            has_html: false,
            attachments: vec![],
        };
    };

    let headers = msg
        .headers()
        .iter()
        .map(|h| HeaderLine {
            name: h.name().to_owned(),
            value: header_value_text(raw, h),
        })
        .collect();

    let attachments = msg
        .attachments()
        .enumerate()
        .map(|(index, p)| {
            let content_type = p
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub),
                    None => ct.ctype().to_owned(),
                })
                .unwrap_or_else(|| "application/octet-stream".into());
            let inline = p
                .content_disposition()
                .is_some_and(|d| d.ctype().eq_ignore_ascii_case("inline"));
            let filename = p.attachment_name().map(str::to_owned);
            let is_message = p.message().is_some()
                || content_type.eq_ignore_ascii_case("message/rfc822")
                || filename
                    .as_deref()
                    .is_some_and(|f| f.to_ascii_lowercase().ends_with(".eml"));
            Attachment {
                index,
                is_message,
                filename,
                content_type,
                size: p.contents().len(),
                content_id: p
                    .content_id()
                    .map(|c| c.trim_matches(['<', '>']).to_owned()),
                inline,
            }
        })
        .collect();

    let has_html = msg
        .html_body
        .iter()
        .any(|&i| msg.parts.get(i as usize).is_some_and(|p| p.is_text_html()));

    Body {
        headers,
        text: msg.body_text(0).map(|t| t.into_owned()),
        has_html,
        attachments,
    }
}
