//! A company template's settings: the shape of `.adtwrap\templates\<name>\template.toml`.
//!
//! A template is a folder. `template.toml` holds the settings a package takes when the
//! template is chosen; every other file is laid over `Release\PSADT` at build, as before.
//! The settings are copied into the package when it is chosen, so a package stands on its
//! own and a later change to the template leaves it alone. Branding is the exception: its
//! images live in the template folder, so the build reads it from the template named in
//! the package.
//!
//! Every field is optional: unset leaves the package's value as it is.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    Action, DeployMode, DeploymentKind, InstallAs, IntuneDelivery, ParamValue, Phase,
    ProcessToClose, Project,
};

pub const TEMPLATE_FILE: &str = "template.toml";
/// The template's own branding images, beside `template.toml`; not laid over the release.
pub const BRANDING_DIR: &str = "branding";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplateSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Put before `Vendor_Name` in the Active Setup key of a new package. Only used when a
    /// package is created, so an existing package keeps its key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_setup_prefix: Option<String>,
    #[serde(skip_serializing_if = "TemplateApp::is_empty")]
    pub app: TemplateApp,
    #[serde(skip_serializing_if = "TemplateDeployment::is_empty")]
    pub deployment: TemplateDeployment,
    #[serde(skip_serializing_if = "TemplateBehaviour::is_empty")]
    pub behaviour: TemplateBehaviour,
    #[serde(skip_serializing_if = "TemplatePortal::is_empty")]
    pub portal: TemplatePortal,
    /// The company's standard for Intune delivery: requirements, dependencies, run time,
    /// restart and detection.
    #[serde(skip_serializing_if = "IntuneDelivery::is_empty")]
    pub intune: IntuneDelivery,
    #[serde(skip_serializing_if = "TemplateBranding::is_empty")]
    pub branding: TemplateBranding,
    /// `config.psd1` values, merged into the package's `[config]`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, BTreeMap<String, ParamValue>>,
    /// Steps added before and after the package's own: Pre and Post only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub install: Vec<Action>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uninstall: Vec<Action>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repair: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplateApp {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplateDeployment {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy_mode: Option<DeployMode>,
    /// Only for a new package: changing it later moves per-user settings around, which
    /// General's Install for does with the packager watching.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_as: Option<InstallAs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub require_admin: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suppress_reboot_exit_code: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oobe_detection: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_detection: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_server_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount_wim: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reboot_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hard_reboot_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_exit_codes: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_exit_codes: Option<Vec<i64>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplateBehaviour {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processes_to_close: Option<Vec<ProcessToClose>>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persist_prompt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_disk_space: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_on_pending_reboot: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimize_windows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_execution: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_progress: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_completion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_prompt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart_countdown: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplatePortal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub information_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<String>>,
}

/// Read at build from the template the package names. Paths are relative to the
/// template folder (`branding\logo.png`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemplateBranding {
    /// Shown in PSADT dialogs (`Toolkit.CompanyName`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_dark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    /// `#0B5CAD`; written to `UI.FluentAccentColor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
}

macro_rules! empty {
    ($($t:ty),*) => {$(
        impl $t {
            pub fn is_empty(&self) -> bool {
                *self == Self::default()
            }
        }
    )*};
}
empty!(
    TemplateSettings,
    TemplateApp,
    TemplateDeployment,
    TemplateBehaviour,
    TemplatePortal,
    TemplateBranding
);

/// One value a template changed in a package, as the confirmation shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// The field's key, as diagnostics use it (`behaviour.defer_times`).
    pub key: String,
    pub before: String,
    pub after: String,
}

/// How a value reads in the confirmation.
trait Shown {
    fn shown(&self) -> String;
}

impl Shown for bool {
    fn shown(&self) -> String {
        if *self { "on" } else { "off" }.into()
    }
}
impl Shown for u32 {
    fn shown(&self) -> String {
        self.to_string()
    }
}
impl Shown for crate::project::IntuneRestart {
    fn shown(&self) -> String {
        match self {
            Self::BasedOnReturnCode => "based on the return code",
            Self::Allow => "allow",
            Self::Suppress => "suppress",
            Self::Force => "force",
        }
        .into()
    }
}
impl Shown for Vec<crate::project::RequirementScript> {
    fn shown(&self) -> String {
        if self.is_empty() {
            return "none".into();
        }
        self.iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
impl Shown for Vec<crate::project::IntuneDependency> {
    fn shown(&self) -> String {
        if self.is_empty() {
            return "none".into();
        }
        self.iter()
            .map(|d| {
                d.package
                    .clone()
                    .or_else(|| d.app_id.clone())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}
impl Shown for Vec<crate::project::Dependency> {
    fn shown(&self) -> String {
        if self.is_empty() {
            return "none".into();
        }
        self.iter()
            .map(|d| {
                d.package()
                    .or_else(|| d.intune_app_id())
                    .or_else(|| d.configmgr_application())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Shown for String {
    fn shown(&self) -> String {
        self.clone()
    }
}
impl Shown for DeployMode {
    fn shown(&self) -> String {
        self.psadt().into()
    }
}
impl Shown for InstallAs {
    fn shown(&self) -> String {
        match self {
            InstallAs::System => "the computer",
            InstallAs::User => "the signed-in user",
        }
        .into()
    }
}
impl Shown for Vec<i64> {
    fn shown(&self) -> String {
        let v: Vec<String> = self.iter().map(i64::to_string).collect();
        v.join(", ")
    }
}
impl Shown for Vec<String> {
    fn shown(&self) -> String {
        self.join(", ")
    }
}
impl Shown for Vec<ProcessToClose> {
    fn shown(&self) -> String {
        let v: Vec<&str> = self.iter().map(ProcessToClose::name).collect();
        v.join(", ")
    }
}
impl<T: Shown> Shown for Option<T> {
    fn shown(&self) -> String {
        self.as_ref().map_or_else(|| "none".into(), Shown::shown)
    }
}
impl Shown for ParamValue {
    fn shown(&self) -> String {
        match self {
            ParamValue::Bool(b) => if *b { "$true" } else { "$false" }.into(),
            ParamValue::Int(i) => i.to_string(),
            ParamValue::Float(f) => f.to_string(),
            ParamValue::String(s) => s.clone(),
            ParamValue::Array(a) => {
                let v: Vec<String> = a.iter().map(Shown::shown).collect();
                v.join(", ")
            }
        }
    }
}

/// Writes `value` into `target` when it differs, noting the change.
fn put<T: Clone + PartialEq + Shown>(
    changes: &mut Vec<Change>,
    key: &str,
    value: &Option<T>,
    target: &mut T,
) {
    if let Some(v) = value
        && target != v
    {
        changes.push(Change {
            key: key.into(),
            before: target.shown(),
            after: v.shown(),
        });
        *target = v.clone();
    }
}

/// As [`put`], for a package field that may be unset.
fn put_opt<T: Clone + PartialEq + Shown>(
    changes: &mut Vec<Change>,
    key: &str,
    value: &Option<T>,
    target: &mut Option<T>,
) {
    if value.is_some() {
        put(changes, key, &Some(value.clone()), target);
    }
}

/// Text from a template: trimmed, and nothing when blank.
fn text(v: &Option<String>) -> Option<String> {
    v.as_ref()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

impl TemplateSettings {
    pub fn actions(&self, kind: DeploymentKind) -> &[Action] {
        match kind {
            DeploymentKind::Install => &self.install,
            DeploymentKind::Uninstall => &self.uninstall,
            DeploymentKind::Repair => &self.repair,
        }
    }

    pub fn actions_mut(&mut self, kind: DeploymentKind) -> &mut Vec<Action> {
        match kind {
            DeploymentKind::Install => &mut self.install,
            DeploymentKind::Uninstall => &mut self.uninstall,
            DeploymentKind::Repair => &mut self.repair,
        }
    }

    /// Writes the template into a package and says what changed.
    ///
    /// `previous` is the template the package had: its steps that are still in the package
    /// unchanged are taken out, so changing template does not leave them behind. `fresh`
    /// is a package being created: only then are Install for and the Active Setup key set.
    /// `supplied` names fields the installer filled in (`deployment.install_as`); those
    /// stay, since the installer knows better than a template.
    pub fn apply(
        &self,
        project: &mut Project,
        previous: Option<&TemplateSettings>,
        fresh: bool,
        supplied: impl Fn(&str) -> bool,
    ) -> Vec<Change> {
        let mut ch = Vec::new();
        let c = &mut ch;

        let a = &self.app;
        if !supplied("app.lang") {
            put(c, "app.lang", &text(&a.lang), &mut project.app.lang);
        }
        put_opt(c, "app.author", &text(&a.author), &mut project.app.author);
        put(
            c,
            "app.script_version",
            &text(&a.script_version),
            &mut project.app.script_version,
        );

        let t = &self.deployment;
        let d = &mut project.deployment;
        put(
            c,
            "deployment.deploy_mode",
            &t.deploy_mode,
            &mut d.deploy_mode,
        );
        // Install for and the administrator rights that go with it: only for a new package
        // whose installer did not say. A user install runs without administrator rights.
        if fresh && !supplied("deployment.install_as") {
            put(c, "deployment.install_as", &t.install_as, &mut d.install_as);
            put(
                c,
                "deployment.require_admin",
                &t.require_admin,
                &mut d.require_admin,
            );
        } else if d.install_as.is_system() {
            put(
                c,
                "deployment.require_admin",
                &t.require_admin,
                &mut d.require_admin,
            );
        }
        put(
            c,
            "deployment.suppress_reboot_exit_code",
            &t.suppress_reboot_exit_code,
            &mut d.suppress_reboot_exit_code,
        );
        put(
            c,
            "deployment.oobe_detection",
            &t.oobe_detection,
            &mut d.oobe_detection,
        );
        put(
            c,
            "deployment.session_detection",
            &t.session_detection,
            &mut d.session_detection,
        );
        put(
            c,
            "deployment.terminal_server_mode",
            &t.terminal_server_mode,
            &mut d.terminal_server_mode,
        );
        put(c, "deployment.mount_wim", &t.mount_wim, &mut d.mount_wim);
        put(
            c,
            "deployment.success_exit_codes",
            &t.success_exit_codes,
            &mut d.success_exit_codes,
        );
        put(
            c,
            "deployment.reboot_exit_codes",
            &t.reboot_exit_codes,
            &mut d.reboot_exit_codes,
        );
        put(
            c,
            "deployment.hard_reboot_exit_codes",
            &t.hard_reboot_exit_codes,
            &mut d.hard_reboot_exit_codes,
        );
        put(
            c,
            "deployment.retry_exit_codes",
            &t.retry_exit_codes,
            &mut d.retry_exit_codes,
        );
        put(
            c,
            "deployment.failure_exit_codes",
            &t.failure_exit_codes,
            &mut d.failure_exit_codes,
        );

        let t = &self.behaviour;
        let b = &mut project.behaviour;
        if !supplied("behaviour.processes_to_close") {
            put(
                c,
                "behaviour.processes_to_close",
                &t.processes_to_close,
                &mut b.processes_to_close,
            );
        }
        put(
            c,
            "behaviour.show_welcome",
            &t.show_welcome,
            &mut b.show_welcome,
        );
        put(
            c,
            "behaviour.allow_defer",
            &t.allow_defer,
            &mut b.allow_defer,
        );
        put(
            c,
            "behaviour.defer_times",
            &t.defer_times,
            &mut b.defer_times,
        );
        put_opt(c, "behaviour.defer_days", &t.defer_days, &mut b.defer_days);
        put(
            c,
            "behaviour.close_countdown",
            &t.close_countdown,
            &mut b.close_countdown,
        );
        put(
            c,
            "behaviour.persist_prompt",
            &t.persist_prompt,
            &mut b.persist_prompt,
        );
        put(
            c,
            "behaviour.check_disk_space",
            &t.check_disk_space,
            &mut b.check_disk_space,
        );
        put(
            c,
            "behaviour.block_on_pending_reboot",
            &t.block_on_pending_reboot,
            &mut b.block_on_pending_reboot,
        );
        put(
            c,
            "behaviour.minimize_windows",
            &t.minimize_windows,
            &mut b.minimize_windows,
        );
        put(
            c,
            "behaviour.block_execution",
            &t.block_execution,
            &mut b.block_execution,
        );
        put_opt(
            c,
            "behaviour.custom_message",
            &text(&t.custom_message),
            &mut b.custom_message,
        );
        put(
            c,
            "behaviour.show_progress",
            &t.show_progress,
            &mut b.show_progress,
        );
        put(
            c,
            "behaviour.show_completion",
            &t.show_completion,
            &mut b.show_completion,
        );
        put_opt(
            c,
            "behaviour.completion_message",
            &text(&t.completion_message),
            &mut b.completion_message,
        );
        put(
            c,
            "behaviour.restart_prompt",
            &t.restart_prompt,
            &mut b.restart_prompt,
        );
        put_opt(
            c,
            "behaviour.restart_countdown",
            &t.restart_countdown,
            &mut b.restart_countdown,
        );

        let t = &self.portal;
        put_opt(
            c,
            "portal.information_url",
            &text(&t.information_url),
            &mut project.portal.information_url,
        );
        let categories = t.categories.as_ref().map(|v| {
            v.iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        });
        put(
            c,
            "portal.categories",
            &categories,
            &mut project.portal.categories,
        );

        let t = &self.intune;
        let i = &mut project.intune;
        put_opt(
            c,
            "intune.max_run_minutes",
            &t.max_run_minutes,
            &mut i.max_run_minutes,
        );
        put_opt(c, "intune.restart", &t.restart, &mut i.restart);
        put_opt(
            c,
            "intune.native_detection",
            &t.native_detection,
            &mut i.native_detection,
        );
        // Lists only when the template has some: an empty one says nothing.
        put(
            c,
            "intune.requirement_scripts",
            &(!t.requirement_scripts.is_empty()).then(|| t.requirement_scripts.clone()),
            &mut i.requirement_scripts,
        );
        // A template's requirements and dependencies, kept under its Intune settings, are
        // the package's shared ones: every deployment tool gets them.
        let r = &mut project.requirements;
        put_opt(
            c,
            "requirements.min_free_disk_mb",
            &t.min_free_disk_mb,
            &mut r.min_free_disk_mb,
        );
        put_opt(
            c,
            "requirements.min_memory_mb",
            &t.min_memory_mb,
            &mut r.min_memory_mb,
        );
        put_opt(
            c,
            "requirements.min_processors",
            &t.min_processors,
            &mut r.min_processors,
        );
        put_opt(
            c,
            "requirements.min_cpu_mhz",
            &t.min_cpu_mhz,
            &mut r.min_cpu_mhz,
        );
        let deps: Vec<crate::project::Dependency> = t
            .dependencies
            .iter()
            .map(|d| crate::project::Dependency {
                package: d.package.clone(),
                intune_app_id: d.app_id.clone(),
                configmgr_application: None,
                auto_install: d.auto_install,
            })
            .collect();
        put(
            c,
            "dependencies",
            &(!deps.is_empty()).then_some(deps),
            &mut project.dependencies,
        );

        for (section, keys) in &self.config {
            let target = project.config.entry(section.clone()).or_default();
            for (key, value) in keys {
                let mut current = target.get(key).cloned();
                put_opt(
                    c,
                    &format!("config.{section}.{key}"),
                    &Some(value.clone()),
                    &mut current,
                );
                if let Some(v) = current {
                    target.insert(key.clone(), v);
                }
            }
        }
        project.config.retain(|_, keys| !keys.is_empty());

        for kind in DeploymentKind::ALL {
            let list = project.actions_mut(kind);
            if let Some(prev) = previous {
                let before = list.len();
                list.retain(|a| a.phase == Phase::Main || !prev.actions(kind).contains(a));
                let removed = before - list.len();
                if removed > 0 {
                    c.push(Change {
                        key: kind.key().into(),
                        before: format!("{removed} step(s) from the previous template"),
                        after: "removed".into(),
                    });
                }
            }
            // Pre steps go first, before the package's own; Post steps at the end. The
            // template's order is kept.
            let mut added = 0;
            let mut pre_at = 0;
            for a in self.actions(kind) {
                if a.phase == Phase::Main || list.contains(a) {
                    continue;
                }
                if a.phase == Phase::Pre {
                    list.insert(pre_at, a.clone());
                    pre_at += 1;
                } else {
                    list.push(a.clone());
                }
                added += 1;
            }
            if added > 0 {
                c.push(Change {
                    key: kind.key().into(),
                    before: String::new(),
                    after: format!("{added} step(s) added"),
                });
            }
        }

        // As before templates: the prefix, then the vendor and name, which the key keeps
        // to `[A-Za-z0-9_.-]` when it is written.
        if fresh
            && let Some(prefix) = text(&self.active_setup_prefix)
            && project.per_user.key.trim().is_empty()
        {
            project.per_user.key = format!(
                "{prefix}_{}_{}",
                project.app.vendor.trim(),
                project.app.name.trim()
            );
        }
        ch
    }

    /// The template a package would make: its settings, the config overrides and the Pre
    /// and Post steps. Branding and the Active Setup prefix are not in a package.
    pub fn capture(project: &Project) -> Self {
        let a = &project.app;
        let d = &project.deployment;
        let b = &project.behaviour;
        let steps = |kind: DeploymentKind| -> Vec<Action> {
            project
                .actions(kind)
                .iter()
                .filter(|a| a.phase != Phase::Main)
                .cloned()
                .collect()
        };
        Self {
            description: None,
            active_setup_prefix: None,
            app: TemplateApp {
                lang: Some(a.lang.clone()),
                author: a.author.clone(),
                script_version: Some(a.script_version.clone()),
            },
            deployment: TemplateDeployment {
                deploy_mode: Some(d.deploy_mode),
                install_as: Some(d.install_as),
                require_admin: Some(d.require_admin),
                suppress_reboot_exit_code: Some(d.suppress_reboot_exit_code),
                oobe_detection: Some(d.oobe_detection),
                session_detection: Some(d.session_detection),
                terminal_server_mode: Some(d.terminal_server_mode),
                mount_wim: Some(d.mount_wim),
                success_exit_codes: Some(d.success_exit_codes.clone()),
                reboot_exit_codes: Some(d.reboot_exit_codes.clone()),
                hard_reboot_exit_codes: Some(d.hard_reboot_exit_codes.clone()),
                retry_exit_codes: Some(d.retry_exit_codes.clone()),
                failure_exit_codes: Some(d.failure_exit_codes.clone()),
            },
            behaviour: TemplateBehaviour {
                // The processes to close belong to the application.
                processes_to_close: None,
                show_welcome: Some(b.show_welcome),
                allow_defer: Some(b.allow_defer),
                defer_times: Some(b.defer_times),
                defer_days: b.defer_days,
                close_countdown: Some(b.close_countdown),
                persist_prompt: Some(b.persist_prompt),
                check_disk_space: Some(b.check_disk_space),
                block_on_pending_reboot: Some(b.block_on_pending_reboot),
                minimize_windows: Some(b.minimize_windows),
                block_execution: Some(b.block_execution),
                custom_message: b.custom_message.clone(),
                show_progress: Some(b.show_progress),
                show_completion: Some(b.show_completion),
                completion_message: b.completion_message.clone(),
                restart_prompt: Some(b.restart_prompt),
                restart_countdown: b.restart_countdown,
            },
            portal: TemplatePortal {
                information_url: project.portal.information_url.clone(),
                categories: (!project.portal.categories.is_empty())
                    .then(|| project.portal.categories.clone()),
            },
            intune: project.intune.clone(),
            branding: TemplateBranding::default(),
            config: project.config.clone(),
            install: steps(DeploymentKind::Install),
            uninstall: steps(DeploymentKind::Uninstall),
            repair: steps(DeploymentKind::Repair),
        }
    }

    /// What is wrong with the template, by key; empty when nothing is.
    pub fn problems(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for kind in DeploymentKind::ALL {
            for (i, a) in self.actions(kind).iter().enumerate() {
                if a.phase == Phase::Main {
                    out.push((
                        format!("{}[{i}]", kind.key()),
                        "a template step must be Pre or Post; Main belongs to the package".into(),
                    ));
                }
                if a.command.is_none() && a.script.is_none() {
                    out.push((
                        format!("{}[{i}]", kind.key()),
                        "the step has neither a command nor a script".into(),
                    ));
                }
            }
        }
        if let Some(c) = &self.branding.accent_color {
            let hex = c.strip_prefix('#').unwrap_or("");
            if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                out.push((
                    "branding.accent_color".into(),
                    "an accent colour is written #RRGGBB".into(),
                ));
            }
        }
        for (key, path) in [
            ("branding.icon", &self.branding.icon),
            ("branding.icon_dark", &self.branding.icon_dark),
            ("branding.banner", &self.branding.banner),
        ] {
            if let Some(p) = path
                && let Some(why) = crate::relpath::relative_path_problem(p)
            {
                out.push((key.into(), format!("{p}: {why}")));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;

    fn project() -> Project {
        Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"))
    }

    fn step(command: &str, phase: Phase) -> Action {
        Action {
            phase,
            command: Some(command.into()),
            ..Default::default()
        }
    }

    #[test]
    fn values_are_copied_in_and_reported() {
        let t = TemplateSettings {
            deployment: TemplateDeployment {
                deploy_mode: Some(DeployMode::Silent),
                ..Default::default()
            },
            behaviour: TemplateBehaviour {
                defer_times: Some(5),
                defer_days: Some(7),
                ..Default::default()
            },
            config: BTreeMap::from([(
                "Toolkit".into(),
                BTreeMap::from([("CompressLogs".into(), ParamValue::Bool(true))]),
            )]),
            ..Default::default()
        };
        let mut p = project();
        let changes = t.apply(&mut p, None, false, |_| false);
        assert_eq!(p.deployment.deploy_mode, DeployMode::Silent);
        assert_eq!(p.behaviour.defer_times, 5);
        assert_eq!(p.behaviour.defer_days, Some(7));
        assert_eq!(p.config["Toolkit"]["CompressLogs"], ParamValue::Bool(true));
        let keys: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "deployment.deploy_mode",
                "behaviour.defer_times",
                "behaviour.defer_days",
                "config.Toolkit.CompressLogs"
            ]
        );
        // Unset: the package's own.
        assert!(p.behaviour.allow_defer);
        // Applying again changes nothing.
        assert!(t.apply(&mut p, None, false, |_| false).is_empty());
    }

    #[test]
    fn install_for_only_on_a_new_package_and_never_over_the_installer() {
        let t = TemplateSettings {
            deployment: TemplateDeployment {
                install_as: Some(InstallAs::User),
                require_admin: Some(false),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p = project();
        t.apply(&mut p, None, false, |_| false);
        assert_eq!(p.deployment.install_as, InstallAs::System);
        t.apply(&mut p, None, true, |k| k == "deployment.install_as");
        assert_eq!(p.deployment.install_as, InstallAs::System);
        t.apply(&mut p, None, true, |_| false);
        assert_eq!(p.deployment.install_as, InstallAs::User);
        assert!(!p.deployment.require_admin);
    }

    #[test]
    fn changing_template_swaps_its_steps_and_keeps_the_packages_own() {
        let old = TemplateSettings {
            install: vec![step("Write-ADTLogEntry", Phase::Pre)],
            ..Default::default()
        };
        let new = TemplateSettings {
            install: vec![
                step("Show-ADTInstallationProgress", Phase::Pre),
                step("Set-ADTRegistryKey", Phase::Post),
            ],
            ..Default::default()
        };
        let mut p = project();
        p.install = vec![step("Start-ADTMsiProcess", Phase::Main)];
        old.apply(&mut p, None, false, |_| false);
        assert_eq!(p.install.len(), 2);
        assert_eq!(p.install[0].command.as_deref(), Some("Write-ADTLogEntry"));
        // A Pre step the packager added stays.
        p.install.insert(1, step("Remove-ADTFile", Phase::Pre));
        new.apply(&mut p, Some(&old), false, |_| false);
        let names: Vec<&str> = p
            .install
            .iter()
            .map(|a| a.command.as_deref().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Show-ADTInstallationProgress",
                "Remove-ADTFile",
                "Start-ADTMsiProcess",
                "Set-ADTRegistryKey"
            ]
        );
    }

    #[test]
    fn capture_then_apply_gives_the_same_settings() {
        let mut p = project();
        p.deployment.deploy_mode = DeployMode::Interactive;
        p.behaviour.close_countdown = 300;
        p.install = vec![
            step("Write-ADTLogEntry", Phase::Pre),
            step("Start-ADTMsiProcess", Phase::Main),
        ];
        let t = TemplateSettings::capture(&p);
        assert_eq!(t.install.len(), 1);
        let mut q = project();
        q.install = vec![step("Start-ADTProcess", Phase::Main)];
        t.apply(&mut q, None, true, |_| false);
        assert_eq!(q.deployment, p.deployment);
        assert_eq!(q.behaviour, p.behaviour);
        assert_eq!(q.install[0].command.as_deref(), Some("Write-ADTLogEntry"));
    }

    #[test]
    fn the_active_setup_prefix_only_on_a_new_package() {
        let t = TemplateSettings {
            active_setup_prefix: Some("Contoso".into()),
            ..Default::default()
        };
        let mut p = project();
        t.apply(&mut p, None, false, |_| false);
        assert!(p.per_user.key.is_empty());
        t.apply(&mut p, None, true, |_| false);
        assert_eq!(p.per_user.key, "Contoso_Igor Pavlov_7-Zip");
        t.apply(&mut p, None, true, |_| false);
        assert_eq!(p.per_user.key, "Contoso_Igor Pavlov_7-Zip");
    }

    #[test]
    fn toml_round_trip_and_problems() {
        let t = TemplateSettings {
            description: Some("Contoso standard".into()),
            deployment: TemplateDeployment {
                deploy_mode: Some(DeployMode::Silent),
                success_exit_codes: Some(vec![0, 1707]),
                ..Default::default()
            },
            branding: TemplateBranding {
                accent_color: Some("#0B5CAD".into()),
                icon: Some(r"branding\logo.png".into()),
                ..Default::default()
            },
            install: vec![step("Write-ADTLogEntry", Phase::Pre)],
            ..Default::default()
        };
        let text = toml::to_string(&t).unwrap();
        let back: TemplateSettings = toml::from_str(&text).unwrap();
        assert_eq!(back, t);
        assert!(t.problems().is_empty());

        let bad = TemplateSettings {
            branding: TemplateBranding {
                accent_color: Some("blue".into()),
                banner: Some(r"..\..\banner.png".into()),
                ..Default::default()
            },
            install: vec![step("Start-ADTMsiProcess", Phase::Main)],
            ..Default::default()
        };
        let keys: Vec<String> = bad.problems().into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            keys,
            ["install[0]", "branding.accent_color", "branding.banner"]
        );
    }
}
