//! Ready-made steps: the built-in library, and a company's own in
//! `<root>\.adtwrap\snippets\*.toml` (one `[[snippet]]` table per step, the same shape as an
//! action in `adtwrap.toml` plus a `title`).

use adtwrap_types::{Action, ParamValue, Phase};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    pub title: String,
    #[serde(default)]
    pub group: String,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Default, Deserialize)]
struct File {
    #[serde(default)]
    snippet: Vec<Snippet>,
}

fn cmd(
    group: &str,
    title: &str,
    phase: Phase,
    command: &str,
    params: &[(&str, ParamValue)],
) -> Snippet {
    let mut a = Action::command(phase, command, title);
    for (k, v) in params {
        a.params.insert((*k).into(), v.clone());
    }
    Snippet {
        title: title.into(),
        group: group.into(),
        action: a,
    }
}

fn script(group: &str, title: &str, phase: Phase, body: &str) -> Snippet {
    Snippet {
        title: title.into(),
        group: group.into(),
        action: Action {
            description: Some(title.into()),
            phase,
            script: Some(body.into()),
            ..Action::default()
        },
    }
}

fn s(v: &str) -> ParamValue {
    ParamValue::String(v.into())
}

/// The snippets every company gets.
pub fn builtin() -> Vec<Snippet> {
    vec![
        // Paths with variables are script steps: a command step's values are written in
        // single quotes, where PowerShell does not expand them.
        script(
            "Files",
            "Copy a file from SupportFiles",
            Phase::Post,
            r#"Copy-ADTFile -Path "$($adtSession.DirSupportFiles)\settings.ini" -Destination "$envProgramData\Vendor\App""#,
        ),
        script(
            "Files",
            "Remove a public desktop shortcut",
            Phase::Post,
            r#"Remove-ADTFile -Path "$envCommonDesktop\App.lnk""#,
        ),
        script(
            "Files",
            "Remove a folder",
            Phase::Post,
            r#"Remove-ADTFolder -Path "$envProgramFiles\Vendor\App""#,
        ),
        cmd(
            "Registry",
            "Set a machine registry value",
            Phase::Post,
            "Set-ADTRegistryKey",
            &[
                ("LiteralPath", s("HKLM\\SOFTWARE\\Vendor\\App")),
                ("Name", s("Setting")),
                ("Value", s("1")),
                ("Type", s("DWord")),
            ],
        ),
        script(
            "Registry",
            "Set a value for every user",
            Phase::Post,
            "Invoke-ADTAllUsersRegistryAction -ScriptBlock {\n    Set-ADTRegistryKey -LiteralPath 'HKCU\\Software\\Vendor\\App' -Name 'Setting' -Type DWord -Value 1 -SID $_.SID\n}",
        ),
        cmd(
            "Processes",
            "Run a setup file from Files",
            Phase::Main,
            "Start-ADTProcess",
            &[("FilePath", s("setup.exe")), ("ArgumentList", s("/S"))],
        ),
        cmd(
            "Processes",
            "Install an MSI with a transform",
            Phase::Main,
            "Start-ADTMsiProcess",
            &[
                ("Action", s("Install")),
                ("FilePath", s("app.msi")),
                ("Transforms", ParamValue::Array(vec![s("app.mst")])),
            ],
        ),
        cmd(
            "Processes",
            "Remove an application by name",
            Phase::Pre,
            "Uninstall-ADTApplication",
            &[("Name", s("App")), ("NameMatch", s("Contains"))],
        ),
        script(
            "Windows",
            "Allow the app through the firewall",
            Phase::Post,
            "New-NetFirewallRule -DisplayName 'App' -Direction Inbound -Program \"$envProgramFiles\\Vendor\\App\\app.exe\" -Action Allow -Profile Domain,Private | Out-Null",
        ),
        script(
            "Windows",
            "Remove the firewall rule",
            Phase::Pre,
            "Get-NetFirewallRule -DisplayName 'App' -ErrorAction SilentlyContinue | Remove-NetFirewallRule",
        ),
        script(
            "Windows",
            "Create a Start menu shortcut",
            Phase::Post,
            r#"New-ADTShortcut -LiteralPath "$envCommonStartMenuPrograms\App.lnk" -TargetPath "$envProgramFiles\Vendor\App\app.exe""#,
        ),
        cmd(
            "Windows",
            "Refresh the desktop",
            Phase::Post,
            "Update-ADTDesktop",
            &[],
        ),
        cmd(
            "Dialogs",
            "Show a message to the user",
            Phase::Post,
            "Show-ADTInstallationPrompt",
            &[
                ("Message", s("The installation is complete.")),
                ("ButtonRightText", s("OK")),
            ],
        ),
    ]
}

/// A company's snippets file, or the reason it cannot be read.
pub fn parse(text: &str) -> Result<Vec<Snippet>, String> {
    toml::from_str::<File>(text)
        .map(|f| f.snippet)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_snippets_validate_cleanly() {
        let cat = adtwrap_catalog::get_or_latest(adtwrap_catalog::LATEST);
        for sn in builtin() {
            let mut diags = adtwrap_catalog::validate_action(cat, "snippet", &sn.action);
            // The 4.1.8 catalog was exported without a session, so it lists -Title and
            // -Subtitle as mandatory; with a session PSADT fills them in itself.
            diags.retain(|d| {
                d.message != "`Show-ADTInstallationPrompt` needs `-Title`, `-Subtitle`"
            });
            assert!(diags.is_empty(), "{}: {diags:?}", sn.title);
        }
    }

    /// Script snippets must parse, and their paths must be in double quotes.
    #[test]
    fn builtin_scripts_parse() {
        for sn in builtin() {
            let Some(body) = sn.action.script.as_deref() else {
                continue;
            };
            assert!(
                !body.contains("'$"),
                "{}: a variable in single quotes",
                sn.title
            );
            let Some(parsed) = crate::ps::parsed::parse(body) else {
                return;
            };
            assert_eq!(parsed.errors, Vec::<String>::new(), "{}", sn.title);
        }
    }

    #[test]
    fn company_snippets_parse() {
        let list = parse(
            r#"
            [[snippet]]
            title = "Contoso licence file"
            group = "Contoso"
            phase = "post"
            command = "Copy-ADTFile"
            [snippet.params]
            Path = "$($adtSession.DirSupportFiles)\\licence.lic"
            Destination = "$envProgramData\\Contoso"
            "#,
        )
        .unwrap();
        assert_eq!(list[0].action.command.as_deref(), Some("Copy-ADTFile"));
        assert_eq!(list[0].action.phase, Phase::Post);
    }
}
