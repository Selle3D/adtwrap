//! Installer frameworks, how to recognise them, and the switches they take.

use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Framework {
    pub id: &'static str,
    pub name: &'static str,
    /// Silent install arguments.
    pub install_args: &'static str,
    /// Arguments for the uninstaller the framework registers, when it takes any.
    pub uninstall_args: Option<&'static str>,
    /// What the packager should check, said once instead of guessed at.
    pub note: Option<&'static str>,
    #[serde(skip)]
    markers: &'static [&'static [u8]],
}

impl Framework {
    pub fn is_msi(&self) -> bool {
        self.id == "msi"
    }
}

pub static WINDOWS_INSTALLER: Framework = Framework {
    id: "msi",
    name: "Windows Installer",
    install_args: "",
    uninstall_args: None,
    note: None,
    markers: &[],
};

/// Checked in order; the first framework with a matching marker wins. More specific
/// frameworks come before ones whose markers can appear inside others (NSIS last).
pub static FRAMEWORKS: &[Framework] = &[
    Framework {
        id: "burn",
        name: "WiX Burn bundle",
        install_args: "/quiet /norestart",
        uninstall_args: Some("/uninstall /quiet /norestart"),
        note: Some(
            "A Burn bundle may chain several MSIs; check what it installs and how it registers.",
        ),
        markers: &[b".wixburn"],
    },
    Framework {
        id: "inno",
        name: "Inno Setup",
        install_args: "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-",
        uninstall_args: Some("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"),
        note: None,
        markers: &[b"Inno Setup Setup Data", b"Inno Setup"],
    },
    Framework {
        id: "installshield",
        name: "InstallShield",
        install_args: "/s /v\"/qn REBOOT=ReallySuppress\"",
        uninstall_args: None,
        note: Some(
            "InstallShield setups often wrap an MSI; extracting it and installing the MSI is usually more reliable.",
        ),
        markers: &[b"InstallShield"],
    },
    Framework {
        id: "advanced",
        name: "Advanced Installer",
        install_args: "/exenoui /qn /norestart",
        uninstall_args: None,
        note: Some(
            "Advanced Installer EXEs wrap an MSI; the MSI's product code is the better uninstall handle.",
        ),
        markers: &[b"Advanced Installer"],
    },
    Framework {
        id: "install4j",
        name: "install4j",
        install_args: "-q",
        uninstall_args: Some("-q"),
        note: None,
        markers: &[b"install4j"],
    },
    Framework {
        id: "bitrock",
        name: "InstallBuilder (BitRock)",
        install_args: "--mode unattended --unattendedmodeui none",
        uninstall_args: Some("--mode unattended"),
        note: None,
        markers: &[b"BitRock", b"InstallBuilder"],
    },
    Framework {
        id: "setupfactory",
        name: "Setup Factory",
        install_args: "/S",
        uninstall_args: Some("/S"),
        note: None,
        markers: &[b"Setup Factory"],
    },
    Framework {
        id: "squirrel",
        name: "Squirrel",
        install_args: "--silent",
        uninstall_args: Some("--uninstall -s"),
        note: Some(
            "Squirrel installs per user into %LOCALAPPDATA%; a machine-wide deployment needs another approach.",
        ),
        markers: &[b"SquirrelSetup", b"Squirrel.Windows"],
    },
    Framework {
        id: "installaware",
        name: "InstallAware",
        install_args: "/s",
        uninstall_args: None,
        note: None,
        markers: &[b"InstallAware"],
    },
    Framework {
        id: "wise",
        name: "Wise Installation",
        install_args: "/s",
        uninstall_args: Some("/s"),
        note: None,
        markers: &[b"WiseMain", b"Wise Installation"],
    },
    Framework {
        id: "7zsfx",
        name: "7-Zip self-extractor",
        install_args: "",
        uninstall_args: None,
        note: Some(
            "A 7-Zip SFX runs whatever its config names; extract it and package the payload.",
        ),
        markers: &[b";!@Install@!UTF-8!", b"7zS.sfx", b"7zSD.sfx"],
    },
    Framework {
        id: "nsis",
        name: "NSIS",
        install_args: "/S",
        uninstall_args: Some("/S"),
        note: Some(
            "Running an NSIS installer again with /S does not uninstall; the uninstall step calls the uninstaller it registers.",
        ),
        markers: &[
            b"Nullsoft.NSIS",
            b"NullsoftInst",
            b"Nullsoft Install System",
        ],
    },
];

/// The first framework whose marker occurs in `haystack`.
pub fn detect(haystacks: &[&[u8]]) -> Option<&'static Framework> {
    FRAMEWORKS.iter().find(|f| {
        f.markers
            .iter()
            .any(|m| haystacks.iter().any(|h| contains(h, m)))
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_identify_frameworks() {
        assert_eq!(
            detect(&[b"..Inno Setup Setup Data (6.2.0).."]).unwrap().id,
            "inno"
        );
        assert_eq!(
            detect(&[b"xx", b"<assemblyIdentity name=\"Nullsoft.NSIS.exehead\""])
                .unwrap()
                .id,
            "nsis"
        );
        assert_eq!(detect(&[b".text\0\0\0.wixburn"]).unwrap().id, "burn");
        assert!(detect(&[b"nothing to see"]).is_none());
    }

    #[test]
    fn burn_wins_over_nsis_strings_inside_it() {
        assert_eq!(detect(&[b".wixburn ... Nullsoft.NSIS"]).unwrap().id, "burn");
    }
}
