//! Optional HTTP basic auth for the UI and API (`--ui-auth user:password`).

use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};

#[derive(Clone)]
pub struct Credentials {
    expected: Vec<u8>,
}

impl Credentials {
    /// Parse `user:password`.
    pub fn parse(spec: &str) -> Option<Self> {
        let (user, pass) = spec.split_once(':')?;
        (!user.is_empty() && !pass.is_empty()).then(|| Self {
            expected: spec.as_bytes().to_vec(),
        })
    }

    fn check(&self, header: Option<&HeaderValue>) -> bool {
        let Some(v) = header.and_then(|h| h.to_str().ok()) else {
            return false;
        };
        let Some(b64) = v
            .strip_prefix("Basic ")
            .or_else(|| v.strip_prefix("basic "))
        else {
            return false;
        };
        let Ok(given) = STANDARD.decode(b64.trim()) else {
            return false;
        };
        constant_time_eq(&given, &self.expected)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub async fn require(
    State(creds): State<Option<Credentials>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(creds) = creds else {
        return next.run(req).await;
    };
    if req.uri().path() == "/healthz" || creds.check(req.headers().get(header::AUTHORIZATION)) {
        return next.run(req).await;
    }
    (
        StatusCode::UNAUTHORIZED,
        [(
            header::WWW_AUTHENTICATE,
            "Basic realm=\"bailee\", charset=\"UTF-8\"",
        )],
        "authentication required",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_basic_header() {
        let c = Credentials::parse("admin:s3cret").unwrap();
        let ok =
            HeaderValue::from_str(&format!("Basic {}", STANDARD.encode("admin:s3cret"))).unwrap();
        let bad =
            HeaderValue::from_str(&format!("Basic {}", STANDARD.encode("admin:nope"))).unwrap();
        assert!(c.check(Some(&ok)));
        assert!(!c.check(Some(&bad)));
        assert!(!c.check(None));
        assert!(Credentials::parse("nocolon").is_none());
    }
}
