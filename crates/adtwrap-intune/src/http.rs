//! The requests the Intune upload makes, behind a trait so the flow can be tested against
//! recorded answers. The real one goes through [`adtwrap_net::agent`]: the Windows
//! certificate store and the system proxy.

use std::time::Duration;

#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Header values, the body and the query string hold the token, the sign-in code and the
/// upload signature: never printed.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &redact(&self.url))
            .field(
                "headers",
                &self.headers.iter().map(|(k, _)| k).collect::<Vec<_>>(),
            )
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl Request {
    pub fn new(method: &'static str, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn json(self, value: &serde_json::Value) -> Self {
        let mut r = self.header("Content-Type", "application/json");
        r.body = serde_json::to_vec(value).expect("JSON serialises");
        r
    }

    pub fn form(self, fields: &[(&str, &str)]) -> Self {
        let body = fields
            .iter()
            .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let mut r = self.header("Content-Type", "application/x-www-form-urlencoded");
        r.body = body.into_bytes();
        r
    }

    pub fn bytes(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub trait Http: Sync {
    /// Sends `r`. An HTTP error status is a response, not an error; only a failure to get
    /// an answer at all is.
    fn send(&self, r: Request) -> std::io::Result<Response>;
}

/// Requests through the system's proxy and certificate store.
pub struct System;

/// Largest answer read: Graph's answers are small; the upload only sends.
const MAX_BODY: u64 = 16 << 20;

/// One agent per host, so the proxy lookup and the connection are made once, not for every
/// request and upload block.
fn agent_for(url: &str) -> ureq::Agent {
    static AGENTS: std::sync::Mutex<Vec<(String, ureq::Agent)>> = std::sync::Mutex::new(Vec::new());
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut all = AGENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, a)) = all.iter().find(|(h, _)| *h == host) {
        return a.clone();
    }
    let a = adtwrap_net::api_agent(url, Duration::from_secs(300));
    all.push((host, a.clone()));
    a
}

impl Http for System {
    fn send(&self, r: Request) -> std::io::Result<Response> {
        let agent = agent_for(&r.url);
        let mut b = ureq::http::Request::builder().method(r.method).uri(&r.url);
        for (k, v) in &r.headers {
            b = b.header(k, v);
        }
        let req = b.body(r.body).map_err(|e| other(&e.to_string()))?;
        let mut resp = agent.run(req).map_err(|e| other(&e.to_string()))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(|e| other(&e.to_string()))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

/// An I/O error whose text never carries a query string: upload URLs hold a signature.
fn other(message: &str) -> std::io::Error {
    std::io::Error::other(redact(message))
}

/// `message` with every URL's query string replaced by `?…`.
pub fn redact(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(i) = rest.find('?') {
        out.push_str(&rest[..i]);
        out.push_str("?…");
        let tail = &rest[i + 1..];
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ')')
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Percent-encodes everything but the unreserved characters of RFC 3986.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Decodes `%XX` and `+` (a space, as forms send it); `None` for a broken escape or text
/// that is not UTF-8.
pub fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The `key=value` pairs of a query string, decoded.
pub fn query_pairs(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((decode(k)?, decode(v)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_round_trips() {
        let s = "https://graph.microsoft.com/.default offline_access ä&=?";
        assert_eq!(decode(&encode(s)).unwrap(), s);
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(decode("a+b%2Fc").unwrap(), "a b/c");
        assert!(decode("%G1").is_none());
        assert!(decode("%2").is_none());
    }

    #[test]
    fn queries_split_into_pairs() {
        assert_eq!(
            query_pairs("code=0.AX%2Fy&state=abc&flag"),
            vec![
                ("code".into(), "0.AX/y".into()),
                ("state".into(), "abc".into()),
                ("flag".into(), String::new())
            ]
        );
    }

    #[test]
    fn signatures_are_redacted() {
        assert_eq!(
            redact("PUT https://x.blob.core.windows.net/c/f?sv=1&sig=SECRET failed"),
            "PUT https://x.blob.core.windows.net/c/f?… failed"
        );
        assert_eq!(redact("no url here"), "no url here");
    }
}
