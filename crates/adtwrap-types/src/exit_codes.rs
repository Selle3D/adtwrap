//! What an exit code means, in a packager's words: the toolkit's own codes, Windows
//! Installer's, Inno Setup's and NSIS's, and the Windows errors installers pass on.

/// The toolkit's codes (PSAppDeployToolkit 4.1) and Windows Installer's, which the toolkit
/// passes on from `msiexec`. Codes no framework shares.
const COMMON: &[(i64, &str)] = &[
    (0, "Success."),
    (
        1601,
        "The Windows Installer service could not be reached: it may be disabled, or Windows is busy installing updates.",
    ),
    (
        1602,
        "Cancelled: the user cancelled, or deferred in the toolkit's welcome dialog (its DeferExitCode).",
    ),
    (
        1603,
        "Fatal error during installation. The MSI log says why: search it for \"Return value 3\" and read the lines just above.",
    ),
    (
        1605,
        "The product is not installed: an uninstall or repair of something that is not there.",
    ),
    (
        1612,
        "The installation source is not available: the cached MSI is gone. Repair from the package's MSI first, then uninstall.",
    ),
    (
        1618,
        "Another installation is in progress, or the toolkit's dialog timed out, or the toolkit waits for a pending restart. Intune and Configuration Manager try again later.",
    ),
    (
        1619,
        "The MSI could not be opened: check the file name in the step and that the file is in Files.",
    ),
    (1620, "The MSI could not be opened: it is not a valid MSI."),
    (
        1622,
        "The MSI log could not be written: check the log folder.",
    ),
    (
        1624,
        "A transform could not be applied: check the MST's name and that it was made for this MSI.",
    ),
    (1625, "A system policy forbids this installation."),
    (
        1633,
        "This MSI is not for this platform: an x64 MSI on 32-bit Windows, or the wrong processor.",
    ),
    (
        1638,
        "Another version of this product is installed already: remove it first (Upgrade rules) or let the MSI upgrade it.",
    ),
    (
        1639,
        "Invalid command line: check the MSI properties and switches.",
    ),
    (1641, "Success; the installer started a restart."),
    (
        1642,
        "The patch could not be installed: the product it patches is missing or another version.",
    ),
    (3010, "Success; a restart is needed to finish."),
    (
        60001,
        "An error in the deployment script that nothing caught. The toolkit's log names the step and the error.",
    ),
    (
        60002,
        "A process the toolkit started failed to run (Start-ADTProcess). The toolkit's log says which.",
    ),
    (
        60008,
        "The toolkit could not start: the module failed to load or the session could not open (often a broken config.psd1 or strings.psd1, or a script blocked by policy).",
    ),
];

/// Windows errors an installer or a step passes on.
const WINDOWS: &[(i64, &str)] = &[
    (2, "The system cannot find the file specified."),
    (3, "The system cannot find the path specified."),
    (5, "Access denied."),
    (87, "A parameter is not valid: check the switches."),
    (
        259,
        "No more data (ERROR_NO_MORE_ITEMS); pnputil returns it when no driver needed adding.",
    ),
    (
        740,
        "The installer needs administrator rights (elevation required).",
    ),
    (1223, "Cancelled by the user."),
    (
        -1073741819,
        "The installer crashed (0xC0000005, access violation).",
    ),
    (
        -1073741510,
        "The installer was stopped (0xC000013A, closed or interrupted).",
    ),
];

/// Inno Setup's codes, for its setup and uninstaller.
const INNO: &[(i64, &str)] = &[
    (1, "Inno Setup: Setup failed to initialize."),
    (
        2,
        "Inno Setup: cancelled before installing, in the wizard or at the first question.",
    ),
    (
        3,
        "Inno Setup: a fatal error while preparing the next phase of the installation.",
    ),
    (
        4,
        "Inno Setup: a fatal error during the installation itself; the Setup log (/LOG) says which.",
    ),
    (
        5,
        "Inno Setup: cancelled during the installation, or Abort at a retry question.",
    ),
    (6, "Inno Setup: Setup was ended by force."),
    (
        7,
        "Inno Setup: \"Preparing to install\" found that Setup cannot go on (often an app that has to be closed).",
    ),
    (
        8,
        "Inno Setup: \"Preparing to install\" found that Setup cannot go on until Windows restarts.",
    ),
];

/// NSIS's codes.
const NSIS: &[(i64, &str)] = &[
    (1, "NSIS: cancelled by the user (or /S was not taken)."),
    (2, "NSIS: stopped by the installer's own script."),
];

fn find(table: &[(i64, &'static str)], code: i64) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, t)| *t)
}

/// What `code` means. `framework` is the installer's (`Inno Setup`, `NSIS`, `MSI` and so
/// on, as adtwrap names it); without it a code that frameworks read differently gets each
/// reading. `None` for a code adtwrap does not know.
pub fn explain(code: i64, framework: Option<&str>) -> Option<String> {
    if let Some(t) = find(COMMON, code) {
        return Some(t.into());
    }
    if (69000..=69999).contains(&code) {
        return Some("A code of the package's own script (69000-69999).".into());
    }
    if (70000..=79999).contains(&code) {
        return Some("A code of a toolkit extension (70000-79999).".into());
    }
    if (60000..=68999).contains(&code) {
        return Some(
            "A code of the toolkit's own (60000-68999); its log says what happened.".into(),
        );
    }
    let fw = framework.unwrap_or("").to_ascii_lowercase();
    let own = if fw.contains("inno") {
        find(INNO, code)
    } else if fw.contains("nsis") {
        find(NSIS, code)
    } else {
        None
    };
    if let Some(t) = own {
        return Some(t.into());
    }
    let readings: Vec<&str> = if fw.is_empty() || fw == "exe" || fw.contains("unknown") {
        [find(WINDOWS, code), find(INNO, code), find(NSIS, code)]
            .into_iter()
            .flatten()
            .collect()
    } else {
        find(WINDOWS, code).into_iter().collect()
    };
    (!readings.is_empty()).then(|| {
        let mut text = readings.join(" Or ");
        if readings.len() > 1 {
            text = format!("Depends on the installer. {text}");
        }
        text
    })
}

/// Whether `code` is a success: 0, or a restart asked for.
pub fn is_success(code: i64) -> bool {
    matches!(code, 0 | 1641 | 3010)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msi_and_toolkit_codes_are_explained() {
        assert!(explain(1603, None).unwrap().contains("Return value 3"));
        assert!(
            explain(1618, Some("MSI"))
                .unwrap()
                .contains("try again later")
        );
        assert!(explain(60001, None).unwrap().contains("toolkit's log"));
        assert!(explain(69001, None).unwrap().contains("own script"));
        assert!(explain(60099, None).unwrap().contains("toolkit's own"));
        assert!(explain(424242, None).is_none());
    }

    #[test]
    fn small_codes_follow_the_framework() {
        assert!(
            explain(2, Some("Inno Setup"))
                .unwrap()
                .starts_with("Inno Setup: cancelled")
        );
        assert!(
            explain(2, Some("NSIS"))
                .unwrap()
                .starts_with("NSIS: stopped")
        );
        // An MSI does not end with Inno's codes; Windows' reading is the one left.
        assert_eq!(
            explain(2, Some("MSI")).unwrap(),
            "The system cannot find the file specified."
        );
        // Not known: every reading, Windows' first.
        let any = explain(2, None).unwrap();
        assert!(
            any.starts_with("Depends on the installer. The system cannot find"),
            "{any}"
        );
        assert!(any.contains("Inno Setup:") && any.contains("NSIS:"));
        assert!(explain(4, Some("NSIS")).is_none());
        assert!(explain(-1073741819, None).unwrap().contains("crashed"));
    }

    #[test]
    fn restarts_count_as_success() {
        assert!(is_success(0) && is_success(3010) && is_success(1641));
        assert!(!is_success(1603) && !is_success(1618));
    }
}
