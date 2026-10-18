//! Who and when: the packager, the machine and the clock, captured once per operation so
//! everything one build writes carries the same values (and tests can fix them).

#[derive(Debug, Clone)]
pub struct Env {
    pub user: String,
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
        let now = chrono::Local::now();
        Self {
            user: std::env::var("USERNAME")
                .or_else(|_| std::env::var("USER"))
                .unwrap_or_else(|_| "unknown".into()),
            machine: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".into()),
            date: now.format("%Y-%m-%d").to_string(),
            datetime: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            epoch: now.timestamp(),
            generator: format!("adtwrap {}", env!("CARGO_PKG_VERSION")),
        }
    }

    pub fn fixed(user: &str, date: &str) -> Self {
        Self {
            user: user.into(),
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
