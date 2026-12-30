//! What a test step left on the machine: the footprint, compared against a snapshot taken
//! before the step or before the first step of the run.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Removed,
    Changed,
}

impl Change {
    pub fn sign(self) -> &'static str {
        match self {
            Self::Added => "+",
            Self::Removed => "-",
            Self::Changed => "~",
        }
    }
}

/// What kind of thing changed. Shortcuts and uninstall entries are files and registry keys
/// shown on their own, as they are what a packager looks for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    UninstallEntries,
    Shortcuts,
    Files,
    Registry,
    Services,
    Tasks,
    Firewall,
    Environment,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::UninstallEntries => "Uninstall entries",
            Self::Shortcuts => "Shortcuts",
            Self::Files => "Files",
            Self::Registry => "Registry",
            Self::Services => "Services",
            Self::Tasks => "Scheduled tasks",
            Self::Firewall => "Firewall rules",
            Self::Environment => "Environment",
        }
    }
}

/// One change. A new folder or registry key stands for everything under it that is new as
/// well; `children` says how many such entries it covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FootprintLine {
    pub change: Change,
    pub category: Category,
    /// A path, `key` or `key|value`, a service, task or rule name, a variable.
    pub item: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub children: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// An uninstall that put the machine back as it was before the first step.
    Clean,
    /// An uninstall after which something of the package is still there.
    LeftBehind,
    /// Not judged: what an install or repair changed.
    Changes,
}

/// A step's footprint after the ignore lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    pub verdict: Verdict,
    /// Changed entries per category, before folding entries into their folders.
    pub counts: Vec<(Category, u32)>,
    /// All changed entries.
    pub total: u32,
    pub lines: Vec<FootprintLine>,
    /// Lines left out to keep the record short; the full list is in `file`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
    /// Entries the ignore lists took out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ignored: u32,
    /// MSIX frameworks the package brought that are still there after an uninstall. Other apps
    /// use them too, as they do a Visual C++ runtime: named, not judged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    /// The full, unfiltered difference as written in the sandbox.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
}

impl FootprintLine {
    /// The ignore pattern that covers this line: its kind, its item, and for a folder or key
    /// with entries inside, everything beneath it.
    pub fn ignore_pattern(&self) -> String {
        let kind = match self.category {
            Category::Files | Category::Shortcuts => "file",
            Category::Registry | Category::UninstallEntries => "registry",
            Category::Services => "service",
            Category::Tasks => "task",
            Category::Firewall => "firewall",
            Category::Environment => "env",
        };
        let below = if self.children > 0 { r"\*" } else { "" };
        format!("{kind}:{}{below}", self.item)
    }
}

/// An entry in Add/Remove Programs that an install added: what detection and the uninstall
/// action can go by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallEntry {
    /// The key as recorded: `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Git_is1`,
    /// or `HKU\<sid>\...` for a per-user install.
    pub key: String,
    pub display_name: String,
    pub display_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstall_string: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_uninstall_string: Option<String>,
    /// Written by Windows Installer: the key's name is the product code.
    #[serde(default)]
    pub msi: bool,
}

/// A detection rule the footprint of an install suggests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectionSuggestion {
    /// What the rule looks at, for the packager: "Uninstall entry 7-Zip 25.01 (x64 edition)".
    pub title: String,
    pub rule: crate::DetectionRule,
}
