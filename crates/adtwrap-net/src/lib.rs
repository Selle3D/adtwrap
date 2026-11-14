//! The HTTP client: the Windows certificate store and the system proxy.
//!
//! Company networks put a proxy between adtwrap and GitHub or Microsoft Graph, usually configured by a PAC
//! file or WPAD, and often a TLS-inspecting gateway whose root certificate is only in the
//! Windows store. So certificates are verified the way Windows verifies them
//! (`rustls-platform-verifier`: the machine's and user's trusted roots, enterprise roots
//! included), and requests go through the proxy Windows would use for the same URL; the
//! `HTTPS_PROXY` family of environment variables still wins when set. Nothing after the
//! download is relaxed: the SHA256 digest and the Authenticode signatures are still checked.

use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};

/// An agent for requests to `url`.
pub fn agent(url: &str) -> ureq::Agent {
    build(url, Duration::from_secs(120), false)
}

/// An agent for API calls to `url`, where an error status is an answer to read: it comes
/// back as a response, not as an error. Each request may take up to `timeout`. Redirects
/// are not followed: the caller checks the host it sends to, and a redirect would take the
/// request somewhere unchecked.
pub fn api_agent(url: &str, timeout: Duration) -> ureq::Agent {
    build(url, timeout, true)
}

fn build(url: &str, timeout: Duration, api: bool) -> ureq::Agent {
    let proxy = ureq::Proxy::try_from_env().or_else(|| system_proxy(url));
    let b = ureq::Agent::config_builder();
    let b = if api { b.max_redirects(0) } else { b };
    b.timeout_global(Some(timeout))
        .http_status_as_error(!api)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .proxy(proxy)
        .build()
        .into()
}

/// The proxy Windows uses for `url`, if any.
fn system_proxy(url: &str) -> Option<ureq::Proxy> {
    let list = imp::proxy_list(url)?;
    let address = pick_proxy(&list, url.starts_with("https:"))?;
    ureq::Proxy::new(&address).ok()
}

/// Picks the proxy for one scheme out of a Windows proxy list: `host:port`,
/// `http=host:port;https=host:port`, or several of either (PAC results list fallbacks).
/// The answer carries a scheme, as `ureq::Proxy` wants.
fn pick_proxy(list: &str, https: bool) -> Option<String> {
    let scheme = if https { "https" } else { "http" };
    let entries: Vec<&str> = list
        .split([';', ' ', '\t', '\r', '\n'])
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    let chosen = entries
        .iter()
        .find_map(|e| {
            e.split_once('=')
                .filter(|(s, _)| s.eq_ignore_ascii_case(scheme))
                .map(|(_, a)| a)
        })
        .or_else(|| entries.iter().copied().find(|e| !e.contains('=')))?
        .trim();
    if chosen.is_empty() {
        return None;
    }
    Some(if chosen.contains("://") {
        chosen.to_string()
    } else {
        format!("http://{chosen}")
    })
}

/// The host of an `http(s)://` URL.
#[cfg_attr(not(windows), allow(dead_code))]
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host.split(':').next().unwrap_or_default()
}

/// Whether `host` is on a Windows proxy bypass list (`ProxyOverride`): `;`-separated
/// patterns with `*` wildcards, and `<local>` for names without a dot.
#[cfg_attr(not(windows), allow(dead_code))]
fn bypassed(host: &str, list: &str) -> bool {
    list.split([';', ' ', ',', '\t', '\r', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| {
            if p.eq_ignore_ascii_case("<local>") {
                return !host.contains('.');
            }
            let p = p.split_once("://").map_or(p, |(_, r)| r);
            glob(&p.to_ascii_lowercase(), &host.to_ascii_lowercase())
        })
}

/// `*` matches any run of characters; everything else matches itself.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
        WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
        WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO, WinHttpCloseHandle,
        WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR, w};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Reads and frees a string WinHTTP allocated with `GlobalAlloc`.
    fn take(p: PWSTR) -> Option<String> {
        if p.is_null() {
            return None;
        }
        // SAFETY: WinHTTP hands out NUL-terminated strings it allocated with GlobalAlloc,
        // which the caller owns and frees exactly once, here.
        let s = unsafe { p.to_string() }.ok();
        let _ = unsafe { GlobalFree(Some(HGLOBAL(p.0.cast()))) };
        s.filter(|s| !s.trim().is_empty())
    }

    enum Auto {
        Proxy(String),
        Direct,
    }

    /// The user's proxy list for `url`: the PAC file or WPAD answer when automatic
    /// configuration is on, else the manual proxy unless the host is bypassed.
    pub fn proxy_list(url: &str) -> Option<String> {
        let mut ie = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        // SAFETY: `ie` is a valid out-parameter; its strings are taken and freed below.
        let ok = unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut ie) }.is_ok();
        let config_url = take(ie.lpszAutoConfigUrl);
        let manual = take(ie.lpszProxy);
        let bypass = take(ie.lpszProxyBypass);
        if !ok {
            return None;
        }
        let detect = ie.fAutoDetect.as_bool();
        if detect || config_url.is_some() {
            match auto_proxy(url, detect, config_url.as_deref()) {
                Some(Auto::Proxy(list)) => return Some(list),
                Some(Auto::Direct) => return None,
                // No PAC file found: Windows falls back to the manual settings too.
                None => {}
            }
        }
        if bypass.is_some_and(|b| super::bypassed(super::host_of(url), &b)) {
            return None;
        }
        manual
    }

    fn auto_proxy(url: &str, detect: bool, config_url: Option<&str>) -> Option<Auto> {
        // SAFETY: plain session open with static strings; closed below.
        let session = unsafe {
            WinHttpOpen(
                w!("adtwrap"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        };
        if session.is_null() {
            return None;
        }
        let config_url = config_url.map(wide);
        let target = wide(url);
        let mut options = WINHTTP_AUTOPROXY_OPTIONS {
            dwFlags: if detect {
                WINHTTP_AUTOPROXY_AUTO_DETECT
            } else {
                0
            } | if config_url.is_some() {
                WINHTTP_AUTOPROXY_CONFIG_URL
            } else {
                0
            },
            dwAutoDetectFlags: if detect {
                WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A
            } else {
                0
            },
            lpszAutoConfigUrl: config_url
                .as_ref()
                .map_or(PCWSTR::null(), |u| PCWSTR(u.as_ptr())),
            fAutoLogonIfChallenged: BOOL::from(true),
            ..Default::default()
        };
        let mut info = WINHTTP_PROXY_INFO::default();
        // SAFETY: `target` and `config_url` outlive the call; `info`'s strings are taken
        // and freed below; the session is closed once.
        let result = unsafe {
            WinHttpGetProxyForUrl(session, PCWSTR(target.as_ptr()), &mut options, &mut info)
        };
        let list = take(info.lpszProxy);
        let _ = take(info.lpszProxyBypass);
        let _ = unsafe { WinHttpCloseHandle(session) };
        result.ok()?;
        Some(match list {
            Some(list) if info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY => Auto::Proxy(list),
            _ => Auto::Direct,
        })
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn proxy_list(_url: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_lists_in_every_windows_shape() {
        assert_eq!(
            pick_proxy("proxy.contoso.local:8080", true).as_deref(),
            Some("http://proxy.contoso.local:8080")
        );
        let per_scheme = "http=web:80;https=secure:8443;ftp=f:21";
        assert_eq!(
            pick_proxy(per_scheme, true).as_deref(),
            Some("http://secure:8443")
        );
        assert_eq!(
            pick_proxy(per_scheme, false).as_deref(),
            Some("http://web:80")
        );
        // A PAC answer with a fallback: the first one.
        assert_eq!(
            pick_proxy("p1.contoso.local:3128; p2.contoso.local:3128", true).as_deref(),
            Some("http://p1.contoso.local:3128")
        );
        assert_eq!(pick_proxy("http=web:80", true), None);
        assert_eq!(pick_proxy("", true), None);
        assert_eq!(
            pick_proxy("http://proxy:8080", true).as_deref(),
            Some("http://proxy:8080")
        );
    }

    #[test]
    fn bypass_lists() {
        let list = "*.contoso.local;10.*;<local>";
        assert!(bypassed("files.contoso.local", list));
        assert!(bypassed("10.1.2.3", list));
        assert!(bypassed("intranet", list));
        assert!(!bypassed("api.github.com", list));
        assert!(bypassed("API.GitHub.com", "*.github.com"));
        assert!(!bypassed("github.com.evil", "*.github.com"));
    }

    #[test]
    fn hosts() {
        assert_eq!(
            host_of("https://api.github.com/repos/x?y=1"),
            "api.github.com"
        );
        assert_eq!(host_of("http://user@host:8080/"), "host");
    }

    #[test]
    fn globs() {
        assert!(glob("a*c", "abbbc"));
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "a-b-c"));
        assert!(!glob("a*b*c", "a-c"));
        assert!(!glob("abc", "abcd"));
    }

    /// The agent builds with the platform verifier and whatever proxy this machine has.
    #[test]
    fn agent_builds() {
        let _ = agent("https://api.github.com/");
    }
}
