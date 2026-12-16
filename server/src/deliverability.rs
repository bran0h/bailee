//! Deliverability checks: DKIM signature verification and a heuristic spam
//! score in the spirit of SpamAssassin (same 5.0 threshold, similar rules).
//! The score is a hint for development, not a prediction of any provider.

use std::{sync::OnceLock, time::Duration};

use mail_auth::{AuthenticatedMessage, DkimResult, MessageAuthenticator};
use mail_parser::{HeaderValue, MessageParser};
use serde::Serialize;

use crate::extract::{self, Kind};

pub const THRESHOLD: f32 = 5.0;
const DNS_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Serialize)]
pub struct Report {
    pub dkim: Dkim,
    pub spam: Spam,
}

#[derive(Debug, Serialize)]
pub struct Dkim {
    /// pass, fail, none (unsigned), or error (could not be checked)
    pub status: &'static str,
    pub signatures: Vec<DkimSignature>,
}

#[derive(Debug, Serialize)]
pub struct DkimSignature {
    pub domain: Option<String>,
    pub selector: Option<String>,
    pub result: &'static str,
    pub detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Spam {
    pub score: f32,
    pub threshold: f32,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Serialize, Clone)]
pub struct Rule {
    pub id: &'static str,
    pub points: f32,
    pub description: String,
}

pub async fn check(raw: &[u8]) -> Report {
    Report {
        dkim: dkim(raw).await,
        spam: spam(raw),
    }
}

fn authenticator() -> Option<&'static MessageAuthenticator> {
    static AUTH: OnceLock<Option<MessageAuthenticator>> = OnceLock::new();
    AUTH.get_or_init(|| {
        MessageAuthenticator::new_system_conf()
            .or_else(|_| MessageAuthenticator::new_cloudflare())
            .ok()
    })
    .as_ref()
}

pub async fn dkim(raw: &[u8]) -> Dkim {
    let Some(message) = AuthenticatedMessage::parse(raw) else {
        return Dkim {
            status: "error",
            signatures: vec![],
        };
    };
    if message.dkim_headers.is_empty() {
        return Dkim {
            status: "none",
            signatures: vec![],
        };
    }
    let Some(auth) = authenticator() else {
        return Dkim {
            status: "error",
            signatures: vec![],
        };
    };
    let Ok(outputs) = tokio::time::timeout(DNS_TIMEOUT, auth.verify_dkim(&message)).await else {
        return Dkim {
            status: "error",
            signatures: vec![DkimSignature {
                domain: None,
                selector: None,
                result: "temperror",
                detail: Some("DNS lookup timed out".into()),
            }],
        };
    };
    let signatures: Vec<DkimSignature> = outputs
        .iter()
        .map(|o| {
            let (result, detail) = match o.result() {
                DkimResult::Pass => ("pass", None),
                DkimResult::Neutral(e) => ("neutral", Some(e.to_string())),
                DkimResult::Fail(e) => ("fail", Some(e.to_string())),
                DkimResult::PermError(e) => ("permerror", Some(e.to_string())),
                DkimResult::TempError(e) => ("temperror", Some(e.to_string())),
                DkimResult::None => ("none", None),
            };
            DkimSignature {
                domain: o.signature().map(|s| s.d.clone()),
                selector: o.signature().map(|s| s.s.clone()),
                result,
                detail,
            }
        })
        .collect();
    let status = if signatures.iter().any(|s| s.result == "pass") {
        "pass"
    } else if signatures.iter().all(|s| s.result == "temperror") {
        "error"
    } else {
        "fail"
    };
    Dkim { status, signatures }
}

const SHORTENERS: &[&str] = &[
    "bit.ly",
    "tinyurl.com",
    "t.co",
    "goo.gl",
    "ow.ly",
    "is.gd",
    "buff.ly",
    "rebrand.ly",
    "cutt.ly",
    "shorturl.at",
    "rb.gy",
    "tiny.cc",
];

const PHRASES: &[&str] = &[
    "100% free",
    "act now",
    "apply now",
    "buy now",
    "cash bonus",
    "click here",
    "congratulations, you",
    "earn money",
    "free gift",
    "guaranteed",
    "limited time",
    "no credit check",
    "once in a lifetime",
    "order now",
    "risk-free",
    "risk free",
    "special promotion",
    "urgent",
    "winner",
    "you have been selected",
];

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()?
        .host_str()
        .map(|h| h.trim_start_matches("www.").to_ascii_lowercase())
}

/// Registrable-ish domain: the last two labels (good enough for a hint).
fn base_domain(host: &str) -> String {
    let labels: Vec<&str> = host.trim_end_matches('.').split('.').collect();
    labels[labels.len().saturating_sub(2)..].join(".")
}

fn address_domain(addr: &str) -> Option<String> {
    addr.rsplit_once('@')
        .map(|(_, d)| d.trim_end_matches('>').to_ascii_lowercase())
}

/// Anchor text that itself looks like a URL or domain, e.g. "www.bank.com".
fn text_as_url(text: &str) -> Option<String> {
    let t = text.trim();
    if t.contains(' ') || !t.contains('.') {
        return None;
    }
    let candidate = if t.starts_with("http://") || t.starts_with("https://") {
        t.to_owned()
    } else {
        format!("https://{t}")
    };
    host_of(&candidate).filter(|h| {
        h.rsplit('.')
            .next()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
    })
}

pub fn spam(raw: &[u8]) -> Spam {
    let mut rules: Vec<Rule> = Vec::new();
    let mut add = |id: &'static str, points: f32, description: String| {
        rules.push(Rule {
            id,
            points,
            description,
        })
    };

    let Some(msg) = MessageParser::default().parse(raw) else {
        return Spam {
            score: 0.0,
            threshold: THRESHOLD,
            rules: vec![],
        };
    };

    if msg.date().is_none() {
        add("MISSING_DATE", 1.0, "No Date header".into());
    }
    if msg.message_id().is_none() {
        add("MISSING_MID", 1.0, "No Message-ID header".into());
    }
    let subject = msg.subject().unwrap_or_default().trim().to_owned();
    if subject.is_empty() {
        add("MISSING_SUBJECT", 1.5, "No subject".into());
    } else {
        let letters: Vec<char> = subject.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() >= 10 && letters.iter().all(|c| c.is_uppercase()) {
            add("SUBJ_ALL_CAPS", 1.0, "Subject is all capitals".into());
        }
        if subject.matches('!').count() >= 3 || subject.contains("!!") {
            add(
                "SUBJ_EXCLAMATION",
                0.5,
                "Subject has several exclamation marks".into(),
            );
        }
    }

    let html = msg.body_html(0).map(|h| h.into_owned());
    let text = msg.body_text(0).map(|t| t.into_owned()).unwrap_or_default();
    let has_text_part = msg
        .text_body
        .iter()
        .any(|&i| msg.part(i).is_some_and(|p| !p.is_text_html()));

    if html.is_some() && !has_text_part {
        add(
            "MIME_HTML_ONLY",
            0.7,
            "HTML without a plain-text alternative".into(),
        );
    }
    if raw
        .windows(12)
        .any(|w| w.eq_ignore_ascii_case(b"content-type"))
        && msg.header("MIME-Version").is_none()
    {
        add("MISSING_MIME_VERSION", 0.5, "No MIME-Version header".into());
    }

    let lower = format!("{} {}", subject.to_lowercase(), text.to_lowercase());
    let hits: Vec<&str> = PHRASES
        .iter()
        .copied()
        .filter(|p| lower.contains(p))
        .collect();
    if !hits.is_empty() {
        add(
            "SPAMMY_PHRASES",
            (hits.len() as f32 * 0.5).min(2.0),
            format!("Phrases often seen in spam: {}", hits.join(", ")),
        );
    }

    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 100 {
        let upper = letters.iter().filter(|c| c.is_uppercase()).count();
        if upper * 2 > letters.len() {
            add(
                "BODY_MOSTLY_CAPS",
                1.0,
                "More than half of the body text is in capitals".into(),
            );
        }
    }

    let resources = extract::resources(html.as_deref(), Some(&text));
    let images = resources.iter().filter(|r| r.kind == Kind::Image).count();
    let visible = text.split_whitespace().map(str::len).sum::<usize>();
    if html.is_some() && images > 0 && visible < 200 {
        add(
            "HTML_IMAGE_RATIO",
            1.5,
            format!("Mostly images: {images} image(s) and only {visible} characters of text"),
        );
    }

    let links: Vec<_> = resources.iter().filter(|r| r.kind == Kind::Link).collect();
    let shortened: Vec<String> = links
        .iter()
        .filter_map(|l| host_of(&l.url))
        .filter(|h| SHORTENERS.contains(&h.as_str()))
        .collect();
    if !shortened.is_empty() {
        add(
            "URL_SHORTENER",
            1.0,
            format!("Links through URL shorteners: {}", shortened.join(", ")),
        );
    }
    if links
        .iter()
        .filter_map(|l| host_of(&l.url))
        .any(|h| h.parse::<std::net::IpAddr>().is_ok() || h.starts_with('['))
    {
        add(
            "NUMERIC_HTTP_ADDR",
            1.0,
            "Links to a bare IP address".into(),
        );
    }
    let mismatched: Vec<String> = links
        .iter()
        .filter_map(|l| {
            let shown = text_as_url(l.text.as_deref()?)?;
            let real = host_of(&l.url)?;
            (base_domain(&shown) != base_domain(&real)).then(|| format!("{shown} → {real}"))
        })
        .collect();
    if !mismatched.is_empty() {
        add(
            "LINK_TEXT_MISMATCH",
            1.5,
            format!(
                "Link text shows a different domain than it opens: {}",
                mismatched.join(", ")
            ),
        );
    }
    if let Some(h) = html.as_deref() {
        let h = h.to_ascii_lowercase();
        let tags: Vec<&str> = ["<script", "<form", "<iframe", "<object", "<embed"]
            .into_iter()
            .filter(|t| h.contains(t))
            .collect();
        if !tags.is_empty() {
            add(
                "HTML_ACTIVE_CONTENT",
                1.0,
                format!(
                    "HTML contains {} (stripped or flagged by most clients)",
                    tags.iter()
                        .map(|t| format!("{t}>"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
    }

    // From display name containing a different address ("PayPal <x@evil>").
    let from = msg.from().and_then(|a| a.first());
    let from_domain = from.and_then(|a| a.address()).and_then(address_domain);
    if let (Some(name), Some(domain)) = (from.and_then(|a| a.name()), &from_domain)
        && let Some(shown) = name
            .split_whitespace()
            .find(|w| w.contains('@'))
            .and_then(address_domain)
        && base_domain(&shown) != base_domain(domain)
    {
        add(
            "FROM_NAME_ADDR_MISMATCH",
            1.0,
            format!("Sender name shows @{shown} but the address is @{domain}"),
        );
    }
    if let (Some(reply), Some(domain)) = (
        msg.reply_to()
            .and_then(|a| a.first())
            .and_then(|a| a.address())
            .and_then(address_domain),
        &from_domain,
    ) && base_domain(&reply) != base_domain(domain)
    {
        add(
            "REPLYTO_DIFF_DOMAIN",
            0.5,
            format!("Reply-To goes to @{reply}, a different domain than From (@{domain})"),
        );
    }
    if let Some(HeaderValue::DateTime(d)) = msg.header("Date") {
        let skew = (d.to_timestamp() - chrono::Utc::now().timestamp()).abs();
        if skew > 86_400 {
            add(
                "DATE_SKEWED",
                1.0,
                "Date header is more than a day off from now".into(),
            );
        }
    }

    // `+ 0.0` turns the -0.0 that an empty float sum yields into 0.0.
    let score = (rules.iter().map(|r| r.points).sum::<f32>() * 10.0).round() / 10.0 + 0.0;
    rules.sort_by(|a, b| b.points.total_cmp(&a.points));
    Spam {
        score,
        threshold: THRESHOLD,
        rules,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(raw: &str) -> Vec<&'static str> {
        spam(raw.as_bytes()).rules.iter().map(|r| r.id).collect()
    }

    #[test]
    fn clean_message_scores_zero() {
        let raw = format!(
            "From: Acme <hello@acme.test>\r\nTo: a@x.test\r\nSubject: Your receipt\r\nDate: {}\r\nMessage-ID: <1@acme.test>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nThanks for your order. Your receipt is attached.\r\n",
            chrono::Utc::now().to_rfc2822()
        );
        let s = spam(raw.as_bytes());
        assert_eq!(s.score, 0.0, "{:?}", s.rules);
        assert!(s.score.is_sign_positive());
    }

    #[test]
    fn spammy_message_is_flagged() {
        let raw = "From: \"support@bank.test\" <x@evil.test>\r\nReply-To: y@other.test\r\nTo: a@x.test\r\nSubject: URGENT WINNER ANNOUNCEMENT!!!\r\nContent-Type: text/html\r\n\r\n<p>Click here: <a href=\"https://bit.ly/x\">bit.ly</a> <a href=\"http://203.0.113.9/login\">www.bank.test</a></p><img src=\"https://x.test/a.png\"><form></form>\r\n";
        let got = ids(raw);
        for want in [
            "MISSING_DATE",
            "MISSING_MID",
            "SUBJ_ALL_CAPS",
            "SUBJ_EXCLAMATION",
            "MIME_HTML_ONLY",
            "SPAMMY_PHRASES",
            "HTML_IMAGE_RATIO",
            "URL_SHORTENER",
            "NUMERIC_HTTP_ADDR",
            "LINK_TEXT_MISMATCH",
            "HTML_ACTIVE_CONTENT",
            "FROM_NAME_ADDR_MISMATCH",
            "REPLYTO_DIFF_DOMAIN",
        ] {
            assert!(got.contains(&want), "missing {want} in {got:?}");
        }
        assert!(spam(raw.as_bytes()).score >= THRESHOLD);
    }

    #[test]
    fn same_site_link_text_is_fine() {
        let raw = "From: a@acme.test\r\nSubject: hi\r\nContent-Type: text/html\r\n\r\n<a href=\"https://app.acme.test/x\">www.acme.test</a> plenty of words here to avoid the image ratio rule\r\n";
        assert!(!ids(raw).contains(&"LINK_TEXT_MISMATCH"));
    }

    #[tokio::test]
    async fn unsigned_message_has_no_dkim() {
        let d = dkim(b"From: a@x.test\r\nSubject: hi\r\n\r\nhi\r\n").await;
        assert_eq!(d.status, "none");
    }
}
