//! Pull links, images and verification codes out of a message, so end-to-end
//! tests can "click the confirmation link" or "type the code" in one call.

use std::{collections::HashSet, sync::LazyLock};

use regex::{Regex, RegexBuilder};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Link,
    Image,
}

#[derive(Debug, Clone, Serialize)]
pub struct Resource {
    pub kind: Kind,
    pub url: String,
    /// Anchor text for links, alt text for images.
    pub text: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Match {
    #[serde(rename = "match")]
    pub whole: String,
    pub groups: Vec<Option<String>>,
}

static ANCHOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<a\b[^>]*?\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>(.*?)</a\s*>"#)
        .unwrap()
});
static IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<img\b[^>]*>"#).unwrap());
static ATTR_SRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap());
static ATTR_ALT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)\balt\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static BARE_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s<>"'()\[\]]+"#).unwrap());
static DEFAULT_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[0-9]{4,8}\b").unwrap());

fn first_group(c: &regex::Captures) -> String {
    (1..c.len())
        .find_map(|i| c.get(i))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default()
}

/// Minimal entity decoding: enough for URLs and short anchor texts.
fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

fn clean_text(html: &str) -> Option<String> {
    let t = decode_entities(&TAG.replace_all(html, " "));
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

pub fn resources(html: Option<&str>, text: Option<&str>) -> Vec<Resource> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |r: Resource, out: &mut Vec<Resource>| {
        if !r.url.is_empty() && seen.insert((r.kind.clone() == Kind::Image, r.url.clone())) {
            out.push(r);
        }
    };

    if let Some(html) = html {
        for c in ANCHOR.captures_iter(html) {
            let url = decode_entities(first_group(&c).trim());
            let inner = c.get(4).map(|m| m.as_str()).unwrap_or_default();
            // An image-only link has no text; fall back to the image's alt.
            let text = clean_text(inner).or_else(|| {
                ATTR_ALT
                    .captures(inner)
                    .map(|a| decode_entities(&first_group(&a)))
                    .filter(|s| !s.is_empty())
            });
            push(
                Resource {
                    kind: Kind::Link,
                    url,
                    text,
                },
                &mut out,
            );
        }
        for tag in IMG.find_iter(html) {
            let tag = tag.as_str();
            let Some(src) = ATTR_SRC
                .captures(tag)
                .map(|c| decode_entities(first_group(&c).trim()))
            else {
                continue;
            };
            let text = ATTR_ALT
                .captures(tag)
                .map(|c| decode_entities(&first_group(&c)));
            push(
                Resource {
                    kind: Kind::Image,
                    url: src,
                    text,
                },
                &mut out,
            );
        }
    }
    if let Some(text) = text {
        for m in BARE_URL.find_iter(text) {
            let url = m
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '!', '?'])
                .to_owned();
            push(
                Resource {
                    kind: Kind::Link,
                    url,
                    text: None,
                },
                &mut out,
            );
        }
    }
    out
}

/// All matches of `pattern` (or 4–8 digit numbers by default) in `text`.
pub fn matches(text: &str, pattern: Option<&str>) -> Result<Vec<Match>, regex::Error> {
    let custom;
    let re: &Regex = match pattern.filter(|p| !p.is_empty()) {
        Some(p) => {
            custom = RegexBuilder::new(p).size_limit(1 << 20).build()?;
            &custom
        }
        None => &DEFAULT_CODE,
    };
    Ok(re
        .captures_iter(text)
        .map(|c| Match {
            whole: c[0].to_owned(),
            groups: (1..c.len())
                .map(|i| c.get(i).map(|m| m.as_str().to_owned()))
                .collect(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_links_and_images() {
        let html = r#"<p><a href="https://a.test/confirm?x=1&amp;y=2" class=btn>Confirm <b>email</b></a>
            <a href='https://a.test/logo'><img src="cid:logo" alt="Logo"></a>
            <img src=https://cdn.test/p.png></p>"#;
        let r = resources(
            Some(html),
            Some("Or visit https://a.test/confirm?x=1&y=2. Thanks"),
        );
        assert_eq!(r[0].url, "https://a.test/confirm?x=1&y=2");
        assert_eq!(r[0].text.as_deref(), Some("Confirm email"));
        assert_eq!(r[1].text.as_deref(), Some("Logo"));
        assert!(
            r.iter()
                .any(|x| x.kind == Kind::Image && x.url == "cid:logo")
        );
        assert!(r.iter().any(|x| x.kind == Kind::Image
            && x.url == "https://cdn.test/p.png"
            && x.text.is_none()));
        // The text URL duplicates the first link.
        assert_eq!(r.iter().filter(|x| x.kind == Kind::Link).count(), 2);
    }

    #[test]
    fn finds_codes() {
        let m = matches("Your code is 482913. Order 12.", None).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].whole, "482913");
        let m = matches("token=abc-123", Some(r"token=([a-z]+)-(\d+)")).unwrap();
        assert_eq!(m[0].groups, vec![Some("abc".into()), Some("123".into())]);
        assert!(matches("x", Some("(")).is_err());
    }
}
