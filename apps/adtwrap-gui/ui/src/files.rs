//! The files the preview shows, and which one to show after a change. No dependencies.
//!
//! Files are named by role, never by file name: the detection script's name follows the
//! application name.

pub const SCRIPT: &str = "script";
pub const DETECT: &str = "detect";
pub const DETECT_WS1: &str = "detect-ws1";
/// `PerUser-<key>.ps1`, the script Active Setup runs for each user.
pub const PER_USER: &str = "per-user";
pub const CONFIG: &str = "config";
pub const STRINGS: &str = "strings";
pub const README: &str = "readme";

/// Every role, in the order the tabs show them.
pub const ORDER: [&str; 7] = [
    SCRIPT, DETECT, DETECT_WS1, PER_USER, CONFIG, STRINGS, README,
];

/// The files an edit of the field `key` (as `validate.rs` names it) is written to.
pub fn home(key: &str) -> &'static [&'static str] {
    if key.starts_with("detection") {
        &[DETECT, DETECT_WS1]
    } else if key == "per_user.key" || key == "per_user.cleanup_on_uninstall" {
        // The stub, and the script that registers and removes it.
        &[PER_USER, SCRIPT]
    } else if key.starts_with("per_user") {
        &[PER_USER]
    } else if key.starts_with("config.") {
        &[CONFIG]
    } else if key == "behaviour.custom_message" {
        &[STRINGS]
    } else if key.starts_with("portal.") || key == "deployment.install_as" {
        &[README]
    } else if key == "app.icon" {
        // The script shows it; config.psd1 takes it as the logo.
        &[SCRIPT, CONFIG]
    } else {
        &[SCRIPT]
    }
}

/// Every role, the edited fields' own files first.
pub fn preferred(keys: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for role in keys.iter().flat_map(|k| home(k)).chain(ORDER.iter()) {
        if !out.contains(role) {
            out.push(role);
        }
    }
    out
}

/// The file to show after a change that marked lines in the files `hit`, when it is not
/// the one shown: the shown file stays while it has a mark (a tab you picked holds),
/// else the first file with one, the edited fields' own files first. `None`: stay.
pub fn choose(shown: &str, keys: &[String], hit: &[&str]) -> Option<&'static str> {
    if hit.contains(&shown) {
        return None;
    }
    preferred(keys)
        .into_iter()
        .find(|role| hit.contains(role))
        .filter(|role| *role != shown)
}

/// Whether lines of the file are coloured as PowerShell (`.ps1`, `.psd1`).
pub fn is_powershell(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".ps1") || name.ends_with(".psd1")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn fields_go_to_their_files() {
        assert_eq!(home("detection[1].key"), [DETECT, DETECT_WS1]);
        assert_eq!(home("config.Toolkit.LogPath"), [CONFIG]);
        assert_eq!(home("behaviour.custom_message"), [STRINGS]);
        assert_eq!(home("behaviour.allow_defer"), [SCRIPT]);
        assert_eq!(home("portal.information_url"), [README]);
        assert_eq!(home("deployment.install_as"), [README]);
        assert_eq!(home("deployment.deploy_mode"), [SCRIPT]);
        assert_eq!(home("app.vendor"), [SCRIPT]);
        assert_eq!(home("app.icon"), [SCRIPT, CONFIG]);
        assert_eq!(home("per_user.registry[0].value"), [PER_USER]);
        assert_eq!(home("per_user.installer.file"), [PER_USER]);
        assert_eq!(home("per_user.key"), [PER_USER, SCRIPT]);
        assert_eq!(
            preferred(&keys(&["portal.notes", "detection[0].op"])),
            [
                README, DETECT, DETECT_WS1, SCRIPT, PER_USER, CONFIG, STRINGS
            ]
        );
        assert_eq!(preferred(&[]), ORDER);
    }

    #[test]
    fn a_change_shows_the_file_it_marked() {
        let rule = keys(&["detection[0].key"]);
        // From the script, which the rule does not reach, to the detection script.
        assert_eq!(choose(SCRIPT, &rule, &[DETECT, README]), Some(DETECT));
        // Only the Workspace ONE script is marked (the other one is not there).
        assert_eq!(choose(SCRIPT, &rule, &[DETECT_WS1]), Some(DETECT_WS1));
        // A file you picked holds while the change marks it too.
        assert_eq!(choose(README, &rule, &[DETECT, README]), None);
        assert_eq!(choose(DETECT_WS1, &rule, &[DETECT, DETECT_WS1]), None);
        // A change that marks nothing moves nothing.
        assert_eq!(choose(CONFIG, &rule, &[]), None);
        // Deploy mode is marked in the script and the document: from the configuration
        // back to the script, its own file.
        let mode = keys(&["deployment.deploy_mode"]);
        assert_eq!(choose(CONFIG, &mode, &[README, SCRIPT]), Some(SCRIPT));
        // A field written elsewhere than its home file goes where it was marked.
        let vendor = keys(&["app.vendor"]);
        assert_eq!(choose(CONFIG, &vendor, &[DETECT, README]), Some(DETECT));
        // Outside changes have no keys: the script first, then the tab order.
        assert_eq!(choose(STRINGS, &[], &[README, CONFIG]), Some(CONFIG));
        assert_eq!(choose(STRINGS, &[], &[STRINGS, SCRIPT]), None);
        let message = keys(&["behaviour.custom_message"]);
        assert_eq!(choose(SCRIPT, &message, &[STRINGS]), Some(STRINGS));
        let portal = keys(&["portal.information_url"]);
        assert_eq!(choose(DETECT, &portal, &[README]), Some(README));
        // A per-user value goes to the stub, also from the script that registers it.
        let value = keys(&["per_user.registry[0].value"]);
        assert_eq!(choose(SCRIPT, &value, &[PER_USER]), Some(PER_USER));
    }

    #[test]
    fn powershell_files() {
        assert!(is_powershell("Detect-7-Zip.ps1"));
        assert!(is_powershell("config.psd1"));
        assert!(!is_powershell("README-DEPLOY.md"));
    }
}
