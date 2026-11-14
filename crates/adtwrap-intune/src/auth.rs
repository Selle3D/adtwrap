//! Signing in to Microsoft Entra ID for Microsoft Graph, as the packager, with the
//! company's own app registration: the authorization code flow with PKCE in the user's
//! default browser, answered to a one-off listener on this machine (`http://localhost:<port>`).
//!
//! Nothing here writes a token anywhere; the caller keeps the refresh token in Credential
//! Manager. Error texts never carry a code or a token.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::graph::Error;
use crate::http::{Http, Request, encode, query_pairs};

/// What adtwrap asks for: managing apps in Intune, staying signed in, and the user's name.
pub const SCOPES: &str =
    "https://graph.microsoft.com/DeviceManagementApps.ReadWrite.All offline_access openid profile";

const LOGIN: &str = "https://login.microsoftonline.com";

/// A company's tenant and app registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    tenant: String,
    client_id: String,
}

/// What a sign-in or a refresh gives.
#[derive(Clone)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Seconds from now.
    pub expires_in: u64,
    /// The signed-in user (`preferred_username`), when Entra said.
    pub account: Option<String>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("expires_in", &self.expires_in)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// `tenant` is the directory's ID or one of its domain names; `client_id` the app
    /// registration's application ID.
    pub fn new(tenant: &str, client_id: &str) -> Result<Self, Error> {
        let tenant = tenant.trim().to_ascii_lowercase();
        let client_id = client_id.trim().to_ascii_lowercase();
        if !(is_guid(&tenant) || is_domain(&tenant)) {
            return Err(Error::Config(format!(
                "the tenant ID \"{tenant}\" is neither a GUID nor a domain name"
            )));
        }
        if !is_guid(&client_id) {
            return Err(Error::Config(format!(
                "the app registration's client ID \"{client_id}\" is not a GUID"
            )));
        }
        Ok(Self { tenant, client_id })
    }

    pub fn tenant(&self) -> &str {
        &self.tenant
    }

    fn endpoint(&self, what: &str) -> String {
        format!("{LOGIN}/{}/oauth2/v2.0/{what}", self.tenant)
    }

    /// The address the browser opens.
    pub fn authorize_url(&self, redirect_uri: &str, challenge: &str, state: &str) -> String {
        let q = [
            ("client_id", self.client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", redirect_uri),
            ("response_mode", "query"),
            ("scope", SCOPES),
            ("state", state),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ];
        let q: Vec<String> = q
            .iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect();
        format!("{}?{}", self.endpoint("authorize"), q.join("&"))
    }

    /// Signs in in the browser `open` starts with the address it is given. Waits for the
    /// answer until `timeout`, or until `cancel` is set.
    pub fn sign_in(
        &self,
        http: &dyn Http,
        open: &dyn Fn(&str) -> std::io::Result<()>,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Tokens, Error> {
        let listener = Loopback::bind()?;
        let redirect_uri = format!("http://localhost:{}", listener.port);
        let verifier = base64url(&random::<32>()?);
        let challenge = base64url(&Sha256::digest(verifier.as_bytes()));
        let state = base64url(&random::<16>()?);
        open(&self.authorize_url(&redirect_uri, &challenge, &state))
            .map_err(|e| Error::Auth(format!("could not open the browser: {e}")))?;
        let code = listener.wait(&state, cancel, timeout)?;
        self.token(
            http,
            &[
                ("client_id", &self.client_id),
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &redirect_uri),
                ("code_verifier", &verifier),
                ("scope", SCOPES),
            ],
        )
    }

    /// A new access token for a refresh token kept from an earlier sign-in.
    pub fn refresh(&self, http: &dyn Http, refresh_token: &str) -> Result<Tokens, Error> {
        self.token(
            http,
            &[
                ("client_id", &self.client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("scope", SCOPES),
            ],
        )
    }

    fn token(&self, http: &dyn Http, form: &[(&str, &str)]) -> Result<Tokens, Error> {
        let r = http
            .send(Request::new("POST", self.endpoint("token")).form(form))
            .map_err(|e| Error::Network(e.to_string()))?;
        let j = r.json();
        if !r.ok() {
            // `error_description` starts with an AADSTS code and its text; the trace and
            // correlation IDs that follow are kept, they help an administrator.
            let what = j["error_description"]
                .as_str()
                .or(j["error"].as_str())
                .unwrap_or("no answer");
            let text = format!(
                "Microsoft Entra ID refused the sign-in (HTTP {}): {}",
                r.status,
                what.lines().next().unwrap_or_default()
            );
            // Only a refused grant means signing in again; a busy service or a proxy that
            // wants its own sign-in does not, and must not end the remembered sign-in.
            return Err(if refused_grant(j["error"].as_str()) {
                Error::Auth(text)
            } else {
                Error::Failed(text)
            });
        }
        let access_token = j["access_token"]
            .as_str()
            .ok_or_else(|| Error::Auth("Microsoft Entra ID gave no access token".into()))?
            .to_string();
        Ok(Tokens {
            access_token,
            refresh_token: j["refresh_token"].as_str().map(str::to_string),
            expires_in: j["expires_in"].as_u64().unwrap_or(3600),
            account: j["id_token"].as_str().and_then(account_of),
        })
    }
}

/// The OAuth errors after which only a new interactive sign-in helps.
fn refused_grant(error: Option<&str>) -> bool {
    matches!(
        error,
        Some(
            "invalid_grant"
                | "interaction_required"
                | "consent_required"
                | "login_required"
                | "invalid_client"
                | "unauthorized_client"
        )
    )
}

/// The `preferred_username` of an ID token. The token came straight from Entra over TLS
/// and is only used to show who is signed in, so its signature is not checked.
fn account_of(id_token: &str) -> Option<String> {
    let payload = id_token.split('.').nth(1)?;
    let mut b64 = payload.replace('-', "+").replace('_', "/");
    while b64.len() % 4 != 0 {
        b64.push('=');
    }
    let json: serde_json::Value = serde_json::from_slice(&crate::decode_base64(&b64)?).ok()?;
    json["preferred_username"].as_str().map(str::to_string)
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::Auth(format!("random numbers: {e}")))?;
    Ok(b)
}

/// Base64url without padding (RFC 4648 §5), as PKCE wants.
pub fn base64url(bytes: &[u8]) -> String {
    crate::base64(bytes)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn is_guid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn is_domain(s: &str) -> bool {
    s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Listens on the loopback addresses for the browser's redirect. `localhost` may resolve to
/// either, so both are bound on the same port when IPv6 is there.
struct Loopback {
    listeners: Vec<TcpListener>,
    port: u16,
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>adtwrap</title>\
<body style=\"font-family:Segoe UI,sans-serif;margin:3em\"><h1>Signed in</h1>\
<p>You can close this window and go back to adtwrap.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>adtwrap</title>\
<body style=\"font-family:Segoe UI,sans-serif;margin:3em\"><h1>Sign-in failed</h1>\
<p>adtwrap shows why. You can close this window.</p>";

impl Loopback {
    fn bind() -> Result<Self, Error> {
        let fail =
            |e: std::io::Error| Error::Auth(format!("could not listen for the sign-in: {e}"));
        // The browser may send the redirect to either address, so both must be ours. A
        // port someone else holds on ::1 means another port; a machine without IPv6
        // loopback listens on 127.0.0.1 only.
        let mut tries = 0;
        let (listeners, port) = loop {
            let v4 = TcpListener::bind(("127.0.0.1", 0)).map_err(fail)?;
            let port = v4.local_addr().map_err(fail)?.port();
            match TcpListener::bind(("::1", port)) {
                Ok(v6) => break (vec![v4, v6], port),
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 20 => tries += 1,
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => return Err(fail(e)),
                Err(_) => break (vec![v4], port),
            }
        };
        for l in &listeners {
            l.set_nonblocking(true)
                .map_err(|e| Error::Auth(e.to_string()))?;
        }
        Ok(Self { listeners, port })
    }

    /// Waits for the redirect that carries `state` and returns its code. Other requests
    /// (a favicon, a stray or forged call) are answered and ignored.
    fn wait(&self, state: &str, cancel: &AtomicBool, timeout: Duration) -> Result<String, Error> {
        let end = Instant::now() + timeout;
        loop {
            for l in &self.listeners {
                match l.accept() {
                    Ok((s, _)) => {
                        if let Some(code) = answer(s, state)? {
                            return Ok(code);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(Error::Auth(format!("sign-in listener: {e}"))),
                }
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= end {
                return Err(Error::Auth(
                    "the sign-in was not finished in the browser in time".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Reads one request; `Some(code)` for the redirect of this sign-in.
fn answer(mut s: TcpStream, state: &str) -> Result<Option<String>, Error> {
    let _ = s.set_nonblocking(false);
    // A browser sends its request at once; a connection that trickles bytes gets two
    // seconds in all, so it cannot hold up the real redirect, Cancel or the timeout.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let target = head
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("GET "))
        .and_then(|l| l.split(' ').next())
        .unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let reply = |s: &mut TcpStream, status: &str, page: &str| {
        let _ = write!(
            s,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
    };
    let pairs = query_pairs(query);
    let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    if path != "/" || get("state") != Some(state) {
        reply(&mut s, "404 Not Found", "");
        return Ok(None);
    }
    if let Some(code) = get("code").filter(|c| !c.is_empty()) {
        reply(&mut s, "200 OK", DONE_PAGE);
        return Ok(Some(code.to_string()));
    }
    reply(&mut s, "200 OK", FAILED_PAGE);
    let why = get("error_description")
        .or(get("error"))
        .unwrap_or("no code in the answer");
    Err(Error::Auth(format!(
        "the sign-in was not completed: {}",
        why.lines().next().unwrap_or_default()
    )))
}

/// Opens `url` in the default browser.
pub fn open_browser(url: &str) -> std::io::Result<()> {
    if !url.starts_with("https://") {
        return Err(std::io::Error::other("only https addresses are opened"));
    }
    let windir = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    // explorer.exe hands an https address to the default browser; it exits with 1 even
    // when it did, so only a failure to start counts.
    std::process::Command::new(std::path::Path::new(&windir).join("explorer.exe"))
        .arg(url)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc_7636() {
        // Appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64url(&Sha256::digest(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn tenants_and_clients_are_checked() {
        let guid = "72f988bf-86f1-41af-91ab-2d7cd011db47";
        assert!(Client::new(guid, guid).is_ok());
        assert!(Client::new("contoso.onmicrosoft.com", guid).is_ok());
        assert_eq!(
            Client::new(" Contoso.COM ", guid).unwrap().tenant(),
            "contoso.com"
        );
        for bad in [
            "",
            "contoso",
            "contoso.com/../x",
            "a b.com",
            "-x.com",
            "x.com?y",
        ] {
            assert!(Client::new(bad, guid).is_err(), "{bad}");
        }
        assert!(Client::new(guid, "not-a-guid").is_err());
    }

    #[test]
    fn the_authorize_url_asks_for_s256() {
        let guid = "72f988bf-86f1-41af-91ab-2d7cd011db47";
        let c = Client::new("contoso.com", guid).unwrap();
        let u = c.authorize_url("http://localhost:5000", "CH", "ST");
        assert!(u.starts_with(
            "https://login.microsoftonline.com/contoso.com/oauth2/v2.0/authorize?client_id="
        ));
        assert!(u.contains("&redirect_uri=http%3A%2F%2Flocalhost%3A5000&"));
        assert!(u.contains("&code_challenge=CH&code_challenge_method=S256"));
        assert!(u.contains("&state=ST&"));
        assert!(u.contains("DeviceManagementApps.ReadWrite.All%20offline_access"));
    }

    #[test]
    fn the_account_comes_from_the_id_token() {
        let payload = base64url(br#"{"preferred_username":"pat@contoso.com"}"#);
        assert_eq!(
            account_of(&format!("x.{payload}.y")).as_deref(),
            Some("pat@contoso.com")
        );
        assert_eq!(account_of("garbage"), None);
    }

    fn send(port: u16, target: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn the_listener_takes_only_its_own_redirect() {
        let l = Loopback::bind().unwrap();
        let port = l.port;
        let client = std::thread::spawn(move || {
            let a = send(port, "/favicon.ico");
            let b = send(port, "/?code=FORGED&state=other");
            let c = send(port, "/?code=0.AX%2Fy&state=S1");
            (a, b, c)
        });
        let never = AtomicBool::new(false);
        let code = l.wait("S1", &never, Duration::from_secs(20)).unwrap();
        assert_eq!(code, "0.AX/y");
        let (a, b, c) = client.join().unwrap();
        assert!(a.starts_with("HTTP/1.1 404"));
        assert!(b.starts_with("HTTP/1.1 404"));
        assert!(c.starts_with("HTTP/1.1 200") && c.contains("Signed in"));
    }

    #[test]
    fn a_trickling_connection_does_not_hold_up_the_redirect() {
        let l = Loopback::bind().unwrap();
        let port = l.port;
        let slow = std::thread::spawn(move || {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            for _ in 0..20 {
                if s.write_all(b"G").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        std::thread::sleep(Duration::from_millis(200));
        let real = std::thread::spawn(move || send(port, "/?code=C&state=S"));
        let started = Instant::now();
        let never = AtomicBool::new(false);
        assert_eq!(l.wait("S", &never, Duration::from_secs(30)).unwrap(), "C");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        real.join().unwrap();
        drop(l);
        slow.join().unwrap();
    }

    #[test]
    fn only_a_refused_grant_ends_the_remembered_sign_in() {
        assert!(refused_grant(Some("invalid_grant")));
        assert!(refused_grant(Some("interaction_required")));
        assert!(!refused_grant(Some("temporarily_unavailable")));
        assert!(!refused_grant(None));
    }

    #[test]
    fn a_refused_sign_in_is_an_error_and_cancel_stops_the_wait() {
        let l = Loopback::bind().unwrap();
        let port = l.port;
        let t = std::thread::spawn(move || {
            send(
                port,
                "/?error=access_denied&error_description=AADSTS65001%3A+no+consent&state=S",
            )
        });
        let never = AtomicBool::new(false);
        let e = l.wait("S", &never, Duration::from_secs(20)).unwrap_err();
        assert!(e.to_string().contains("AADSTS65001: no consent"), "{e}");
        t.join().unwrap();

        let l = Loopback::bind().unwrap();
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            l.wait("S", &cancel, Duration::from_secs(20)),
            Err(Error::Cancelled)
        ));
    }
}
