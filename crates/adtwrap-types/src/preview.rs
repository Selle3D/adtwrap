//! What the Upgrade rules would remove on a computer, as `Uninstall-ADTApplication` decides.

use serde::{Deserialize, Serialize};

/// One installed application a rule matched, and whether the rule removes it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewApp {
    pub name: String,
    pub version: String,
    pub publisher: String,
    /// Installed by Windows Installer.
    pub msi: bool,
    /// `machine`, `machine32` (the 32-bit view) or `user` (the signed-in user's own).
    pub scope: String,
    pub removed: bool,
    /// Why it is left alone, when it is.
    pub why: String,
    /// For an EXE: `quiet` (QuietUninstallString) or `plain` (UninstallString, which may
    /// show the uninstaller's own dialogs unless the rule gives arguments).
    pub command: String,
}

/// What one rule matched.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RulePreview {
    pub rule: usize,
    pub apps: Vec<PreviewApp>,
    /// Why the rule cannot be judged (an invalid regular expression), when it cannot.
    pub error: String,
}
