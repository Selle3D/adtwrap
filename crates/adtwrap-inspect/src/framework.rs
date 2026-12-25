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
    /// Arguments that unpack the MSI (or the payload) the setup carries into `{out}`,
    /// without installing it; run in Windows Sandbox, each in turn until one does.
    pub extract: &'static [&'static str],
    /// Arguments that record an answer file into `{out}` while someone goes through the
    /// setup on the sandbox desktop.
    pub record: Option<&'static str>,
    /// Switches the framework takes besides the silent ones, for the install step.
    pub options: &'static [FrameworkOption],
    #[serde(skip)]
    markers: &'static [&'static [u8]],
}

/// A switch an installer framework takes with a value: an install folder, a log file, an
/// answer file, components.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FrameworkOption {
    pub id: &'static str,
    pub label: &'static str,
    /// The switch with `{}` where the value goes.
    pub format: &'static str,
    pub hint: &'static str,
    /// It is the whole argument list (an InstallShield answer file replaces /s /v"...").
    pub replaces: bool,
    /// It must come last (NSIS reads `/D=` to the end of the line).
    pub last: bool,
}

impl FrameworkOption {
    /// The switch as written before its value: `/DIR=`, `/log `.
    fn prefix(&self) -> &str {
        self.format
            .split("{}")
            .next()
            .unwrap_or(self.format)
            .trim_end_matches('"')
    }
}

/// The framework named `name` (as the project's source record keeps it) or with that id.
pub fn by_name(name: &str) -> Option<&'static Framework> {
    FRAMEWORKS.iter().find(|f| {
        f.name.eq_ignore_ascii_case(name.trim()) || f.id.eq_ignore_ascii_case(name.trim())
    })
}

/// `args` with `option` set to `value`: the switch replaces one already there, comes
/// before a switch that must be last, and an option that replaces the arguments is all of
/// them. An empty value takes the switch out.
pub fn with_option(args: &str, option: &FrameworkOption, value: &str) -> String {
    let value = value.trim();
    let set = option.format.replace("{}", value);
    if option.replaces {
        return if value.is_empty() { String::new() } else { set };
    }
    let prefix = option.prefix().to_ascii_lowercase();
    // The arguments as switches; a quoted value stays with its switch.
    let mut parts = split_args(args);
    parts.retain(|p| !p.to_ascii_lowercase().starts_with(&prefix));
    if !value.is_empty() {
        if option.last {
            parts.push(set);
        } else {
            // Before a switch that has to stay last (NSIS /D=).
            let at = parts
                .iter()
                .position(|p| p.to_ascii_uppercase().starts_with("/D="))
                .unwrap_or(parts.len());
            parts.insert(at, set);
        }
    }
    parts.join(" ")
}

/// Command-line arguments split at spaces outside quotes, with an NSIS `/D=` taking the
/// rest of the line.
fn split_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let chars: Vec<char> = args.trim().chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if cur.is_empty()
            && !quoted
            && chars[i..]
                .iter()
                .take(3)
                .collect::<String>()
                .eq_ignore_ascii_case("/D=")
        {
            out.push(chars[i..].iter().collect::<String>().trim().to_string());
            return out;
        }
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ' ' if !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub static WINDOWS_INSTALLER: Framework = Framework {
    id: "msi",
    name: "Windows Installer",
    install_args: "",
    uninstall_args: None,
    note: None,
    extract: &[],
    record: None,
    options: &[],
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
        // `/layout` only lays out the packages a bundle downloads; the ones it carries stay
        // inside it (tried with the Visual C++ runtime), so there is nothing to unpack this way.
        extract: &[],
        record: None,
        options: &[
            FrameworkOption {
                id: "log",
                label: "Log file",
                format: "/log \"{}\"",
                hint: "A full path; Burn writes its own log and one per package next to it.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "folder",
                label: "Install folder",
                format: "InstallFolder=\"{}\"",
                hint: "Many bundles name the variable InstallFolder; check the bundle's documentation.",
                replaces: false,
                last: false,
            },
        ],
        markers: &[b".wixburn"],
    },
    Framework {
        id: "inno",
        name: "Inno Setup",
        install_args: "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-",
        uninstall_args: Some("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"),
        note: None,
        extract: &[],
        record: None,
        options: &[
            FrameworkOption {
                id: "folder",
                label: "Install folder",
                format: "/DIR=\"{}\"",
                hint: "A full path.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "log",
                label: "Log file",
                format: "/LOG=\"{}\"",
                hint: "A full path.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "components",
                label: "Components",
                format: "/COMPONENTS=\"{}\"",
                hint: "Comma-separated component names, as the setup's /? or its [Components] list names them.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "tasks",
                label: "Tasks",
                format: "/TASKS=\"{}\"",
                hint: "Comma-separated; only these tasks run. A ! before a name turns it off.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "mergetasks",
                label: "Merge tasks",
                format: "/MERGETASKS=\"{}\"",
                hint: "Like Tasks, but added to the defaults: !desktopicon turns the desktop icon off.",
                replaces: false,
                last: false,
            },
        ],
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
        // A setup around an MSI (Basic MSI) writes the MSI to the /b folder; /x makes it stop
        // there, as there is nothing to uninstall. /extract_all is for InstallScript ones:
        // the other kind does not know it and opens a window.
        extract: &["/s /x /b\"{out}\" /v\"/qn\"", "/extract_all:\"{out}\""],
        record: Some("/r /f1\"{out}\\setup.iss\""),
        options: &[
            FrameworkOption {
                id: "answer",
                label: "Answer file (InstallScript)",
                format: "/s /f1\"{}\"",
                hint: "A setup.iss recorded with setup.exe /r for this version. Put it in Files and give its full path at run time, such as C:\\Windows\\Temp\\setup.iss copied there in a Pre step, or record it in Windows Sandbox. Replaces the other switches.",
                replaces: true,
                last: false,
            },
            FrameworkOption {
                id: "log",
                label: "Log file (InstallScript)",
                format: "/f2\"{}\"",
                hint: "A full path; used with an answer file.",
                replaces: false,
                last: false,
            },
        ],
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
        extract: &["/extract:\"{out}\""],
        record: None,
        options: &[
            FrameworkOption {
                id: "log",
                label: "Log file",
                format: "/L*V \"{}\"",
                hint: "A full path; the Windows Installer log of the MSI inside.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "folder",
                label: "Install folder",
                format: "APPDIR=\"{}\"",
                hint: "A full path; the MSI property most Advanced Installer setups use.",
                replaces: false,
                last: false,
            },
        ],
        markers: &[b"Advanced Installer"],
    },
    Framework {
        id: "install4j",
        name: "install4j",
        install_args: "-q",
        uninstall_args: Some("-q"),
        note: None,
        extract: &[],
        record: None,
        options: &[
            FrameworkOption {
                id: "answer",
                label: "Response file",
                format: "-varfile \"{}\"",
                hint: "A response.varfile from an earlier install (.install4j folder) or written by hand; a full path.",
                replaces: false,
                last: false,
            },
            FrameworkOption {
                id: "folder",
                label: "Install folder",
                format: "-dir \"{}\"",
                hint: "A full path.",
                replaces: false,
                last: false,
            },
        ],
        markers: &[b"install4j"],
    },
    Framework {
        id: "bitrock",
        name: "InstallBuilder (BitRock)",
        install_args: "--mode unattended --unattendedmodeui none",
        uninstall_args: Some("--mode unattended"),
        note: None,
        extract: &[],
        record: None,
        options: &[FrameworkOption {
            id: "folder",
            label: "Install folder",
            format: "--prefix \"{}\"",
            hint: "A full path.",
            replaces: false,
            last: false,
        }],
        markers: &[b"BitRock", b"InstallBuilder"],
    },
    Framework {
        id: "setupfactory",
        name: "Setup Factory",
        install_args: "/S",
        uninstall_args: Some("/S"),
        note: None,
        extract: &[],
        record: None,
        options: &[],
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
        extract: &[],
        record: None,
        options: &[],
        markers: &[b"SquirrelSetup", b"Squirrel.Windows"],
    },
    Framework {
        id: "installaware",
        name: "InstallAware",
        install_args: "/s",
        uninstall_args: None,
        note: None,
        extract: &[],
        record: None,
        options: &[],
        markers: &[b"InstallAware"],
    },
    Framework {
        id: "wise",
        name: "Wise Installation",
        install_args: "/s",
        uninstall_args: Some("/s"),
        note: None,
        extract: &[],
        record: None,
        options: &[],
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
        extract: &[],
        record: None,
        options: &[],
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
        extract: &[],
        record: None,
        options: &[FrameworkOption {
            id: "folder",
            label: "Install folder",
            format: "/D={}",
            hint: "A full path without quotes, even with spaces: NSIS reads everything after /D= to the end, so it is always written last.",
            replaces: false,
            last: true,
        }],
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

    fn option(framework: &str, id: &str) -> &'static FrameworkOption {
        by_name(framework)
            .unwrap()
            .options
            .iter()
            .find(|o| o.id == id)
            .unwrap()
    }

    #[test]
    fn options_are_added_replaced_and_taken_out() {
        let inno = by_name("Inno Setup").unwrap();
        let args = with_option(inno.install_args, option("inno", "folder"), r"C:\Apps\Tool");
        assert_eq!(
            args,
            r#"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR="C:\Apps\Tool""#
        );
        // Set again, it replaces the first; empty, it goes.
        let args = with_option(&args, option("inno", "folder"), r"D:\Tool");
        assert_eq!(args.matches("/DIR=").count(), 1);
        assert!(args.ends_with(r#"/DIR="D:\Tool""#), "{args}");
        let args = with_option(&args, option("inno", "mergetasks"), "!desktopicon");
        assert!(args.contains(r#"/MERGETASKS="!desktopicon""#));
        let args = with_option(&args, option("inno", "folder"), "");
        assert!(!args.contains("/DIR="), "{args}");

        // NSIS reads /D= to the end: it stays last, unquoted, spaces and all.
        let nsis = with_option("/S", option("nsis", "folder"), r"C:\Program Files\Tool");
        assert_eq!(nsis, r"/S /D=C:\Program Files\Tool");
        assert_eq!(
            with_option(&nsis, option("nsis", "folder"), r"D:\Tool"),
            r"/S /D=D:\Tool"
        );

        // An InstallShield answer file is the whole argument list.
        let is = by_name("installshield").unwrap();
        let args = with_option(
            is.install_args,
            option("installshield", "answer"),
            r"C:\Windows\Temp\setup.iss",
        );
        assert_eq!(args, r#"/s /f1"C:\Windows\Temp\setup.iss""#);
    }

    #[test]
    fn unpacking_and_recording_write_to_the_result_folder() {
        for f in FRAMEWORKS {
            for args in f.extract.iter().copied().chain(f.record) {
                assert!(args.contains("{out}"), "{}: {args}", f.id);
            }
        }
        assert!(by_name("burn").unwrap().extract.is_empty());
        assert!(by_name("advanced").unwrap().extract[0].starts_with("/extract"));
        assert!(
            by_name("installshield")
                .unwrap()
                .record
                .unwrap()
                .starts_with("/r ")
        );
        assert!(by_name("nsis").unwrap().extract.is_empty());
    }

    #[test]
    fn every_framework_is_found_by_its_name_and_id() {
        for f in FRAMEWORKS {
            assert_eq!(by_name(f.name).unwrap().id, f.id);
            assert_eq!(by_name(f.id).unwrap().id, f.id);
            for o in f.options {
                assert!(o.format.contains("{}"), "{} {}", f.id, o.id);
            }
        }
    }

    #[test]
    fn burn_wins_over_nsis_strings_inside_it() {
        assert_eq!(detect(&[b".wixburn ... Nullsoft.NSIS"]).unwrap().id, "burn");
    }
}
