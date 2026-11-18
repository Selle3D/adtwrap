//! What the Upgrade rules would remove on this computer. The installed applications are read
//! from the registry the way `Uninstall-ADTApplication` reads them, and every rule is judged
//! with PowerShell's own `-like` and `-match`, so the answer is the toolkit's. Nothing is run
//! or changed.

use adtwrap_types::preview::RulePreview;
use adtwrap_types::{ApplicationType, NameMatch, Project, UpgradeRule};
use serde::Serialize;

use crate::{Error, Result};

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
# Windows PowerShell passes a JSON array on as one object: unrolled here.
$rules = @($env:ADTWRAP_UPGRADE_RULES | ConvertFrom-Json | ForEach-Object { $_ })
$hotfix = [System.Text.RegularExpressions.Regex]::new('((?i)kb\d+|(Cumulative|Security) Update|Hotfix)', 'IgnoreCase')
if ($env:ADTWRAP_UPGRADE_APPS) {
    $apps = @($env:ADTWRAP_UPGRADE_APPS | ConvertFrom-Json | ForEach-Object { $_ })
} else {
    $apps = foreach ($p in @(
            @('HKEY_CURRENT_USER\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'user'),
            @('HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'machine'),
            @('HKEY_LOCAL_MACHINE\SOFTWARE\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall', 'machine32'))) {
        foreach ($k in (Get-ChildItem -LiteralPath "Registry::$($p[0])" -ErrorAction Ignore)) {
            [pscustomobject]@{
                Key = $k.PSChildName
                Scope = $p[1]
                DisplayName = $k.GetValue('DisplayName', $null)
                DisplayVersion = $k.GetValue('DisplayVersion', $null)
                Publisher = $k.GetValue('Publisher', $null)
                WindowsInstaller = [bool]$k.GetValue('WindowsInstaller', 0)
                UninstallString = $k.GetValue('UninstallString', $null)
                QuietUninstallString = $k.GetValue('QuietUninstallString', $null)
            }
        }
    }
}
function Pad([System.Version]$v) {
    [System.Version]::new($v.Major, $v.Minor, [System.Math]::Max($v.Build, 0), [System.Math]::Max($v.Revision, 0))
}
$out = for ($i = 0; $i -lt $rules.Count; $i++) {
    $r = $rules[$i]
    # Get-ADTApplication throws on a pattern that does not parse, which stops the deployment.
    if ($r.kind -eq 'name' -and $r.name_match -eq 'regex') {
        try { $null = [System.Text.RegularExpressions.Regex]::new([string]$r.name) } catch {
            [pscustomobject]@{ rule = $i; apps = @(); error = 'The display name is not a valid regular expression. Uninstall-ADTApplication stops with an error, and the deployment fails.' }
            continue
        }
    }
    $rows = foreach ($a in $apps) {
        $name = [string]$a.DisplayName
        if ([string]::IsNullOrWhiteSpace($name)) { continue }
        $uninst = [string]$a.UninstallString
        if ([string]::IsNullOrWhiteSpace($uninst.Replace('"', ''))) { $uninst = '' }
        $quiet = [string]$a.QuietUninstallString
        if ([string]::IsNullOrWhiteSpace($quiet.Replace('"', ''))) { $quiet = '' }
        $msi = [bool]$a.WindowsInstaller -or ($uninst -match 'msiexec') -or ($quiet -match 'msiexec')
        $why = ''
        if ($r.kind -eq 'product-code') {
            $g = [guid]::Empty; $h = [guid]::Empty
            if (!($msi -and [guid]::TryParse([string]$a.Key, [ref]$g) -and [guid]::TryParse([string]$r.name, [ref]$h) -and $g -eq $h)) { continue }
        } else {
            $hit = switch ($r.name_match) {
                'exact' { $name -eq $r.name }
                'wildcard' { $name -like $r.name }
                'regex' { $name -match $r.name }
                default { $name -like "*$($r.name)*" }
            }
            if (!$hit) { continue }
            if ($hotfix.Matches($name).Count) {
                $why = 'an update or hotfix, which the toolkit leaves alone'
            } elseif ($r.application_type -eq 'msi' -and !$msi) {
                $why = 'installed by an EXE; the rule only takes MSI'
            } elseif ($r.application_type -eq 'exe' -and $msi) {
                $why = 'installed by an MSI; the rule only takes EXE'
            } elseif ($r.older_than) {
                $older = try { (Pad ([System.Version]$a.DisplayVersion)) -lt [System.Version]$r.older_than } catch { $false }
                if (!$older) {
                    $why = if ($a.DisplayVersion) { "version $($a.DisplayVersion) is not older than $($r.shown_version)" } else { "no version to compare with $($r.shown_version)" }
                }
            }
            if (!$why -and !$msi -and !$quiet -and !$uninst) { $why = 'no uninstall command in the registry' }
        }
        if (!$why -and $a.Scope -eq 'user' -and $r.system) {
            $why = 'installed for this user only; the deployment runs as SYSTEM and does not see it'
        }
        [pscustomobject]@{
            name = $name
            version = [string]$a.DisplayVersion
            publisher = [string]$a.Publisher
            msi = $msi
            scope = [string]$a.Scope
            removed = !$why
            why = $why
            command = if ($msi) { '' } elseif ($quiet) { 'quiet' } elseif ($uninst) { 'plain' } else { '' }
        }
    }
    [pscustomobject]@{ rule = $i; apps = @($rows | Sort-Object -Property name, version) }
}
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
ConvertTo-Json -InputObject @($out) -Depth 4 -Compress
"#;

/// A rule as the script reads it.
#[derive(Serialize)]
struct ScriptRule {
    kind: &'static str,
    /// The display name, or the product code.
    name: String,
    name_match: &'static str,
    application_type: &'static str,
    /// Padded to four parts, as the generated script compares it.
    older_than: String,
    shown_version: String,
    system: bool,
}

fn script_rules(project: &Project) -> Vec<ScriptRule> {
    let system = project.deployment.install_as.is_system();
    project
        .upgrade
        .iter()
        .map(|r| match r {
            UpgradeRule::ProductCode { product_code, .. } => ScriptRule {
                kind: "product-code",
                name: product_code.trim().to_string(),
                name_match: "",
                application_type: "msi",
                older_than: String::new(),
                shown_version: String::new(),
                system,
            },
            UpgradeRule::Name {
                name,
                name_match,
                application_type,
                older_than,
                ..
            } => {
                let older = older_than.as_deref().map(str::trim).unwrap_or_default();
                ScriptRule {
                    kind: "name",
                    name: name.clone(),
                    name_match: match name_match {
                        NameMatch::Contains => "contains",
                        NameMatch::Exact => "exact",
                        NameMatch::Wildcard => "wildcard",
                        NameMatch::Regex => "regex",
                    },
                    application_type: match application_type {
                        ApplicationType::All => "all",
                        ApplicationType::Msi => "msi",
                        ApplicationType::Exe => "exe",
                    },
                    older_than: if older.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "{older}{}",
                            ".0".repeat(4usize.saturating_sub(older.split('.').count()))
                        )
                    },
                    shown_version: older.to_string(),
                    system,
                }
            }
        })
        .collect()
}

/// What each Upgrade rule matches on this computer. `apps`, when given, is a JSON list of
/// installed applications to judge instead of the registry (for tests).
pub fn upgrade_preview(project: &Project, apps: Option<&str>) -> Result<Vec<RulePreview>> {
    if project.upgrade.is_empty() {
        return Ok(Vec::new());
    }
    let rules =
        serde_json::to_string(&script_rules(project)).map_err(|e| Error::Other(e.to_string()))?;
    let mut cmd = adtwrap_process::powershell_command();
    cmd.env_remove("PSModulePath");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &adtwrap_psadt::encode_command(SCRIPT),
    ]);
    cmd.env("ADTWRAP_UPGRADE_RULES", rules);
    match apps {
        Some(a) => cmd.env("ADTWRAP_UPGRADE_APPS", a),
        None => cmd.env_remove("ADTWRAP_UPGRADE_APPS"),
    };
    let out = cmd
        .output()
        .map_err(|e| Error::Other(format!("could not start Windows PowerShell: {e}")))?;
    if !out.status.success() {
        return Err(Error::Other(format!(
            "reading the installed applications failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(text.trim())
        .map_err(|e| Error::Other(format!("could not read the installed applications: {e}")))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use adtwrap_types::{App, InstallAs};

    const APPS: &str = r#"[
        {"Key":"{11111111-1111-1111-1111-111111111111}","Scope":"machine","DisplayName":"7-Zip 23.01 (x64 edition)","DisplayVersion":"23.01.00.0","WindowsInstaller":true,"UninstallString":"MsiExec.exe /X{11111111-1111-1111-1111-111111111111}"},
        {"Key":"7-Zip","Scope":"machine32","DisplayName":"7-Zip 24.09","DisplayVersion":"24.09","UninstallString":"\"C:\\Program Files (x86)\\7-Zip\\Uninstall.exe\""},
        {"Key":"7zUser","Scope":"user","DisplayName":"7-Zip 19.00","DisplayVersion":"19.00","QuietUninstallString":"\"C:\\u\\uninst.exe\" /S"},
        {"Key":"KB1","Scope":"machine","DisplayName":"Security Update for 7-Zip (KB123)","DisplayVersion":"1.0"},
        {"Key":"other","Scope":"machine","DisplayName":"Notepad++","DisplayVersion":"8.0","UninstallString":"x.exe"},
        {"Key":"noname","Scope":"machine","DisplayVersion":"1.0"}
    ]"#;

    fn project(rules: Vec<UpgradeRule>) -> Project {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.upgrade = rules;
        p
    }

    fn name_rule(
        name: &str,
        m: NameMatch,
        ty: ApplicationType,
        older: Option<&str>,
    ) -> UpgradeRule {
        UpgradeRule::Name {
            name: name.into(),
            name_match: m,
            application_type: ty,
            older_than: older.map(Into::into),
            exe_arguments: None,
            description: None,
        }
    }

    #[test]
    fn a_name_rule_is_judged_as_the_toolkit_judges_it() {
        let p = project(vec![
            name_rule(
                "7-Zip",
                NameMatch::Contains,
                ApplicationType::All,
                Some("24.09"),
            ),
            name_rule("7-zip 2*", NameMatch::Wildcard, ApplicationType::Msi, None),
            UpgradeRule::ProductCode {
                product_code: "{11111111-1111-1111-1111-111111111111}".into(),
                description: None,
            },
        ]);
        let got = upgrade_preview(&p, Some(APPS)).unwrap();
        let rows = |i: usize| -> Vec<(String, bool, String)> {
            got[i]
                .apps
                .iter()
                .map(|a| (a.name.clone(), a.removed, a.why.clone()))
                .collect()
        };
        let r0 = rows(0);
        assert_eq!(r0.len(), 4, "{r0:#?}");
        // An older MSI goes; the same version stays; the user's own is not seen as SYSTEM;
        // the hotfix is left alone; Notepad++ and the entry with no name are not listed.
        assert!(r0[0].0 == "7-Zip 19.00" && !r0[0].1 && r0[0].2.contains("this user only"));
        assert!(r0[1].0 == "7-Zip 23.01 (x64 edition)" && r0[1].1);
        assert!(r0[2].0 == "7-Zip 24.09" && !r0[2].1 && r0[2].2.contains("not older than 24.09"));
        assert!(!r0[3].1 && r0[3].2.contains("hotfix"));
        assert_eq!(got[0].apps[2].command, "plain");
        // Wildcard, case-insensitive, MSI only.
        let r1 = rows(1);
        assert!(r1.iter().any(|r| r.0.starts_with("7-Zip 23") && r.1));
        assert!(
            r1.iter()
                .any(|r| r.0 == "7-Zip 24.09" && r.2.contains("only takes MSI"))
        );
        // The product code finds the MSI by its key.
        assert_eq!(
            rows(2),
            [("7-Zip 23.01 (x64 edition)".to_string(), true, String::new())]
        );

        // Installed as the user, the user's own entry is removed.
        let mut p = p;
        p.deployment.install_as = InstallAs::User;
        let got = upgrade_preview(&p, Some(APPS)).unwrap();
        assert!(
            got[0]
                .apps
                .iter()
                .any(|a| a.name == "7-Zip 19.00" && a.removed)
        );
    }

    #[test]
    fn a_pattern_that_does_not_parse_is_reported() {
        let p = project(vec![
            name_rule("([", NameMatch::Regex, ApplicationType::All, None),
            name_rule("^7-Zip 2", NameMatch::Regex, ApplicationType::All, None),
        ]);
        let got = upgrade_preview(&p, Some(APPS)).unwrap();
        assert!(got[0].apps.is_empty() && got[0].error.contains("not a valid regular expression"));
        assert!(
            got[1].error.is_empty() && got[1].apps.len() == 2,
            "{:#?}",
            got[1]
        );
    }

    #[test]
    fn this_computer_can_be_read() {
        let p = project(vec![name_rule(
            "a name no application has 9f3c",
            NameMatch::Exact,
            ApplicationType::All,
            None,
        )]);
        let got = upgrade_preview(&p, None).unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].apps.is_empty());
    }
}
