//! Who and when: the packager, the machine and the clock, captured once per operation so
//! everything one build writes carries the same values (and tests can fix them).

#[derive(Debug, Clone)]
pub struct Env {
    pub user: String,
    /// The Windows account the process runs as, `DOMAIN\user`, read from its token:
    /// unlike `user` (from %USERNAME%) it cannot be set by whoever runs adtwrap. What an
    /// approval compares.
    pub account: String,
    pub machine: String,
    /// `yyyy-MM-dd`
    pub date: String,
    /// RFC 3339, local time.
    pub datetime: String,
    pub epoch: i64,
    pub generator: String,
}

impl Env {
    pub fn current() -> Self {
        let now = adtwrap_workspace::clock::LocalTime::now();
        Self {
            user: std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_else(|_| "unknown".into()),
            account: account().unwrap_or_else(|| "unknown".into()),
            machine: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".into()),
            date: now.date(),
            datetime: now.rfc3339(),
            epoch: now.epoch,
            generator: format!("adtwrap {}", env!("CARGO_PKG_VERSION")),
        }
    }

    pub fn fixed(user: &str, date: &str) -> Self {
        Self {
            user: user.into(),
            account: format!("TEST\\{user}"),
            machine: "TEST".into(),
            date: date.into(),
            datetime: format!("{date}T12:00:00+00:00"),
            epoch: 0,
            generator: "adtwrap test".into(),
        }
    }

    pub fn lock_info(&self) -> adtwrap_workspace::lock::LockInfo {
        adtwrap_workspace::lock::LockInfo {
            user: self.user.clone(),
            machine: self.machine.clone(),
            since: self.datetime.clone(),
            since_epoch: self.epoch,
            token: adtwrap_workspace::lock::process_token(),
        }
    }
}

/// The account of this process's token, `DOMAIN\user`.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn account() -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::{PCWSTR, PWSTR};

    // SAFETY: the token handle is closed on every path; the buffers outlive the calls
    // that fill them, and the SID read points into `buf`.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let got = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        );
        let _ = CloseHandle(token);
        got.ok()?;
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut name = vec![0u16; 256];
        let mut domain = vec![0u16; 256];
        let (mut nlen, mut dlen) = (256u32, 256u32);
        let mut kind = SID_NAME_USE::default();
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut nlen,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut dlen,
            &mut kind,
        )
        .ok()?;
        let name = String::from_utf16_lossy(&name[..nlen as usize]);
        let domain = String::from_utf16_lossy(&domain[..dlen as usize]);
        Some(format!("{domain}\\{name}"))
    }
}

#[cfg(not(windows))]
pub fn account() -> Option<String> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn the_account_is_read_from_the_token() {
        let a = super::account().unwrap();
        let (domain, name) = a.split_once('\\').unwrap();
        assert!(!domain.is_empty() && !name.is_empty(), "{a}");
    }
}
