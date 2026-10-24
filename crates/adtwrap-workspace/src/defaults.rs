//! Values a new package starts with instead of the built-in ones.
//!
//! Both the company (`company.toml`, `[package_defaults]`) and the packager
//! (`settings.toml`, `[package_defaults]`) can set them; the company's value wins, then
//! the packager's, then the built-in one. They are applied once, when a package is
//! created: changing a default later leaves existing packages alone.

use adtwrap_types::{DeployMode, InstallAs, Project};
use serde::{Deserialize, Serialize};

/// Every field is optional: `None` falls through to the next level.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PackageDefaults {
    /// `[app] author`; the built-in one is the signed-in user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// `[app] lang`; the built-in one is `EN`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy_mode: Option<DeployMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_as: Option<InstallAs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_admin: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_welcome: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_defer: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_times: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub close_countdown: Option<u32>,
    /// Company Portal: the information URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub information_url: Option<String>,
    /// Company Portal: the categories.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<String>>,
}

impl PackageDefaults {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// These defaults, with `below` filling in what they leave unset.
    pub fn over(&self, below: &Self) -> Self {
        fn pick<T: Clone>(a: &Option<T>, b: &Option<T>) -> Option<T> {
            a.clone().or_else(|| b.clone())
        }
        Self {
            author: pick(&self.author, &below.author),
            lang: pick(&self.lang, &below.lang),
            deploy_mode: pick(&self.deploy_mode, &below.deploy_mode),
            install_as: pick(&self.install_as, &below.install_as),
            require_admin: pick(&self.require_admin, &below.require_admin),
            success_exit_codes: pick(&self.success_exit_codes, &below.success_exit_codes),
            reboot_exit_codes: pick(&self.reboot_exit_codes, &below.reboot_exit_codes),
            show_welcome: pick(&self.show_welcome, &below.show_welcome),
            allow_defer: pick(&self.allow_defer, &below.allow_defer),
            defer_times: pick(&self.defer_times, &below.defer_times),
            defer_days: pick(&self.defer_days, &below.defer_days),
            close_countdown: pick(&self.close_countdown, &below.close_countdown),
            information_url: pick(&self.information_url, &below.information_url),
            categories: pick(&self.categories, &below.categories),
        }
    }

    /// Writes the defaults into a new project. `supplied` names the fields the installer
    /// filled in (as `deployment.install_as`): those stay, since the installer knows better
    /// than a default (a per-user installer installs for the user whatever the default).
    pub fn apply(&self, project: &mut Project, supplied: impl Fn(&str) -> bool) {
        fn set<T: Clone>(
            supplied: &dyn Fn(&str) -> bool,
            key: &str,
            value: &Option<T>,
            target: &mut T,
        ) {
            if let Some(v) = value
                && !supplied(key)
            {
                *target = v.clone();
            }
        }
        let s: &dyn Fn(&str) -> bool = &supplied;
        let text = |v: &Option<String>| v.as_ref().map(|t| t.trim().to_string());
        if let Some(author) = text(&self.author).filter(|a| !a.is_empty()) {
            project.app.author = Some(author);
        }
        if let Some(lang) = text(&self.lang).filter(|l| !l.is_empty()) {
            set(s, "app.lang", &Some(lang), &mut project.app.lang);
        }
        let d = &mut project.deployment;
        set(
            s,
            "deployment.deploy_mode",
            &self.deploy_mode,
            &mut d.deploy_mode,
        );
        // Installing for the user means without administrator rights, as the installer's
        // own guess does; a default that says otherwise is taken as it stands.
        if !s("deployment.install_as") {
            set(
                s,
                "deployment.install_as",
                &self.install_as,
                &mut d.install_as,
            );
            set(
                s,
                "deployment.require_admin",
                &self.require_admin,
                &mut d.require_admin,
            );
        }
        set(
            s,
            "deployment.success_exit_codes",
            &self.success_exit_codes,
            &mut d.success_exit_codes,
        );
        set(
            s,
            "deployment.reboot_exit_codes",
            &self.reboot_exit_codes,
            &mut d.reboot_exit_codes,
        );
        let b = &mut project.behaviour;
        set(
            s,
            "behaviour.show_welcome",
            &self.show_welcome,
            &mut b.show_welcome,
        );
        set(
            s,
            "behaviour.allow_defer",
            &self.allow_defer,
            &mut b.allow_defer,
        );
        set(
            s,
            "behaviour.defer_times",
            &self.defer_times,
            &mut b.defer_times,
        );
        if self.defer_days.is_some() {
            b.defer_days = self.defer_days;
        }
        set(
            s,
            "behaviour.close_countdown",
            &self.close_countdown,
            &mut b.close_countdown,
        );
        if let Some(url) = text(&self.information_url).filter(|u| !u.is_empty()) {
            project.portal.information_url = Some(url);
        }
        if let Some(categories) = &self.categories {
            project.portal.categories = categories
                .iter()
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::App;

    #[test]
    fn the_company_wins_then_the_packager_then_built_in() {
        let company = PackageDefaults {
            deploy_mode: Some(DeployMode::Silent),
            categories: Some(vec!["Utilities".into()]),
            ..Default::default()
        };
        let personal = PackageDefaults {
            deploy_mode: Some(DeployMode::Interactive),
            lang: Some("SV".into()),
            close_countdown: Some(120),
            ..Default::default()
        };
        let merged = company.over(&personal);
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        merged.apply(&mut p, |_| false);
        assert_eq!(p.deployment.deploy_mode, DeployMode::Silent);
        assert_eq!(p.app.lang, "SV");
        assert_eq!(p.behaviour.close_countdown, 120);
        assert_eq!(p.portal.categories, ["Utilities"]);
        // Unset: built-in.
        assert!(p.deployment.require_admin);
        assert_eq!(p.behaviour.defer_times, 3);
    }

    #[test]
    fn what_the_installer_supplied_stays() {
        let d = PackageDefaults {
            install_as: Some(InstallAs::System),
            require_admin: Some(true),
            ..Default::default()
        };
        let mut p = Project::new(App::new("Microsoft", "VS Code", "1.90"));
        p.deployment.install_as = InstallAs::User;
        p.deployment.require_admin = false;
        d.apply(&mut p, |k| k == "deployment.install_as");
        assert_eq!(p.deployment.install_as, InstallAs::User);
        assert!(!p.deployment.require_admin);
    }
}
