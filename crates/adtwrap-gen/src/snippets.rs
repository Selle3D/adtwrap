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
        script(
            "Config files",
            "Set a value in an INI file",
            Phase::Post,
            r#"# -Force creates the file if it is not there yet.
Set-ADTIniValue -FilePath "$envProgramData\Vendor\App\app.ini" -Section 'Settings' -Key 'AutoUpdate' -Value '0' -Force"#,
        ),
        script(
            "Config files",
            "Remove a value from an INI file",
            Phase::Post,
            r#"# Leave out -Key to remove the whole section.
Remove-ADTIniValue -FilePath "$envProgramData\Vendor\App\app.ini" -Section 'Settings' -Key 'AutoUpdate'"#,
        ),
        script(
            "Config files",
            "Set a value in an XML file",
            Phase::Post,
            r#"# The XPath picks the elements; the attribute is set on each. Nothing matching stops the
# step, so a changed file format is seen instead of skipped.
$file = "$envProgramFiles\Vendor\App\app.config"
$xpath = '//appSettings/add[@key="AutoUpdate"]'
$xml = [System.Xml.XmlDocument]::new()
$xml.PreserveWhitespace = $true
$xml.Load($file)
$nodes = $xml.SelectNodes($xpath)
if (-not $nodes.Count) { throw "Nothing in $file matches $xpath." }
foreach ($node in $nodes) { $node.SetAttribute('value', 'false') }
$xml.Save($file)"#,
        ),
        script(
            "Config files",
            "Set a value in a JSON file",
            Phase::Post,
            r#"# Windows PowerShell reads plain JSON only: a file with comments stops the step. The file
# is written back without a byte order mark, which some apps do not read; its layout and key
# order change, its values do not.
$file = "$envProgramData\Vendor\App\settings.json"
$json = [System.IO.File]::ReadAllText($file) | ConvertFrom-Json
# For a nested value, start from its object: $json.update | Add-Member ...
$json | Add-Member -NotePropertyName 'autoUpdate' -NotePropertyValue $false -Force
[System.IO.File]::WriteAllText($file, ($json | ConvertTo-Json -Depth 100), [System.Text.UTF8Encoding]::new($false))"#,
        ),
        script(
            "Services and drivers",
            "Stop a service before the install",
            Phase::Pre,
            r#"# Stops the services that depend on it too. Nothing happens if it is not installed.
if (Test-ADTServiceExists -Name 'AppService') {
    Stop-ADTServiceAndDependencies -Name 'AppService'
}"#,
        ),
        script(
            "Services and drivers",
            "Start a service after the install",
            Phase::Post,
            r#"if (Test-ADTServiceExists -Name 'AppService') {
    Start-ADTServiceAndDependencies -Name 'AppService'
}"#,
        ),
        script(
            "Services and drivers",
            "Set how a service starts",
            Phase::Post,
            r#"# Automatic, Automatic (Delayed Start), Manual or Disabled.
if (Test-ADTServiceExists -Name 'AppService') {
    Set-ADTServiceStartMode -Service 'AppService' -StartMode 'Automatic (Delayed Start)'
}"#,
        ),
        script(
            "Services and drivers",
            "Create a service",
            Phase::Post,
            r#"# For an app whose files are copied rather than installed. It restarts after a failure:
# twice after a minute, then not until the failure count resets a day later.
$name = 'AppService'
if (-not (Test-ADTServiceExists -Name $name)) {
    New-Service -Name $name -DisplayName 'App service' -BinaryPathName "`"$envProgramFiles\Vendor\App\service.exe`"" -StartupType Automatic | Out-Null
}
Start-ADTProcess -FilePath "$envSystem32Directory\sc.exe" -ArgumentList "failure $name reset= 86400 actions= restart/60000/restart/60000//" -CreateNoWindow
Start-ADTServiceAndDependencies -Name $name"#,
        ),
        script(
            "Services and drivers",
            "Remove a service",
            Phase::Pre,
            r#"$name = 'AppService'
if (Test-ADTServiceExists -Name $name) {
    Stop-ADTServiceAndDependencies -Name $name
    Start-ADTProcess -FilePath "$envSystem32Directory\sc.exe" -ArgumentList "delete $name" -CreateNoWindow
}"#,
        ),
        script(
            "Services and drivers",
            "Install a driver from SupportFiles",
            Phase::Post,
            r#"# Adds every .inf under SupportFiles\Driver to the driver store and installs it on the
# devices it fits. 259: nothing to update, as when no such device is connected.
Start-ADTProcess -FilePath "$envSystem32Directory\pnputil.exe" -ArgumentList "/add-driver `"$($adtSession.DirSupportFiles)\Driver\*.inf`" /subdirs /install" -CreateNoWindow -SuccessExitCodes 0, 259 -RebootExitCodes 3010"#,
        ),
        script(
            "Services and drivers",
            "Remove a driver",
            Phase::Pre,
            r#"# The driver store names an added driver oemNN.inf; it is found by the .inf it came from.
Get-WindowsDriver -Online | Where-Object { (Split-Path -Path $_.OriginalFileName -Leaf) -eq 'app.inf' } | ForEach-Object {
    Start-ADTProcess -FilePath "$envSystem32Directory\pnputil.exe" -ArgumentList "/delete-driver $($_.Driver) /uninstall /force" -CreateNoWindow -RebootExitCodes 3010
}"#,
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
        // A key in a package is readable by anyone who can read the package: hiding the
        // arguments keeps it out of the log and the documents, not out of the script.
        cmd(
            "Licences",
            "Install an MSI with a licence key, hidden",
            Phase::Main,
            "Start-ADTMsiProcess",
            &[
                ("Action", s("Install")),
                ("FilePath", s("app.msi")),
                (
                    "AdditionalArgumentList",
                    ParamValue::Array(vec![s("PIDKEY=XXXXX-XXXXX-XXXXX")]),
                ),
                ("SecureArgumentList", ParamValue::Bool(true)),
            ],
        ),
        script(
            "Licences",
            "Copy a licence file for the machine",
            Phase::Post,
            r#"# From SupportFiles. Anyone who can read the package can read the file.
Copy-ADTFile -Path "$($adtSession.DirSupportFiles)\licence.lic" -Destination "$envProgramData\Vendor\App""#,
        ),
        script(
            "Licences",
            "Remove the licence file",
            Phase::Post,
            r#"$folder = "$envProgramData\Vendor\App"
Remove-ADTFile -Path "$folder\licence.lic"
# The folders go too when nothing else is left in them.
foreach ($path in $folder, (Split-Path -Path $folder)) {
    if ((Test-Path -LiteralPath $path) -and -not (Get-ChildItem -LiteralPath $path -Force)) {
        Remove-ADTFolder -Path $path
    }
}"#,
        ),
        script(
            "Licences",
            "Point the app at a licence server",
            Phase::Post,
            r#"# A FlexLM-style port@server setting for the machine. Apps started in a new sign-in or as a
# new task see it; a program a later step of this deployment starts does not.
Set-ADTRegistryKey -LiteralPath 'HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment' -Name 'APP_LICENSE_FILE' -Value '27000@licence-server' -Type String
Update-ADTEnvironmentPsProvider"#,
        ),
        script(
            "Licences",
            "Remove the licence server setting",
            Phase::Post,
            r#"Remove-ADTRegistryKey -LiteralPath 'HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment' -Name 'APP_LICENSE_FILE'
Update-ADTEnvironmentPsProvider"#,
        ),
        script(
            "Licences",
            "Write a licence for every user",
            Phase::Post,
            r#"# For an app that reads its licence from HKCU: written into every profile on the machine,
# and into the default profile for users who sign in later. The toolkit log shows the value.
Invoke-ADTAllUsersRegistryAction -ScriptBlock {
    Set-ADTRegistryKey -LiteralPath 'HKCU\Software\Vendor\App\Licence' -Name 'Key' -Value 'XXXXX-XXXXX-XXXXX' -Type String -SID $_.SID
}"#,
        ),
        script(
            "Licences",
            "Remove the licence from every user",
            Phase::Post,
            r#"Invoke-ADTAllUsersRegistryAction -ScriptBlock {
    Remove-ADTRegistryKey -LiteralPath 'HKCU\Software\Vendor\App\Licence' -Recurse -SID $_.SID
    # The keys above it go too when nothing else is left in them.
    foreach ($key in 'Software\Vendor\App', 'Software\Vendor') {
        $path = "Registry::HKEY_USERS\$($_.SID)\$key"
        $item = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
        if (-not $item) { continue }
        $empty = $item.SubKeyCount -eq 0 -and $item.ValueCount -eq 0
        # Closed at once: an open key keeps the toolkit from unloading the user's hive.
        $item.Close()
        if ($empty) { Remove-Item -LiteralPath $path }
    }
}"#,
        ),
        script(
            "Stubborn uninstalls",
            "Remove every version, EXE uninstallers quietly",
            Phase::Main,
            r#"# MSI versions by product code; EXE versions with their uninstaller and its silent switch
# (/S for NSIS, /VERYSILENT /NORESTART for Inno Setup). Many EXE uninstallers start a copy
# of themselves and exit at once: -WaitForChildProcesses waits for that copy to finish.
Uninstall-ADTApplication -Name 'App' -NameMatch Exact -ApplicationType MSI
Uninstall-ADTApplication -Name 'App' -NameMatch Exact -ApplicationType EXE -ArgumentList '/S' -WaitForChildProcesses"#,
        ),
        script(
            "Stubborn uninstalls",
            "Remove an MSI whose cached copy is gone",
            Phase::Main,
            r#"# When Windows's own copy of the MSI and its source are both gone, removing it fails with
# 1612 or 1635, also when given the MSI itself. A repair from the package's MSI in Files
# (the same version) puts Windows's copy back; then it can be removed by product code.
Start-ADTMsiProcess -Action Repair -FilePath 'app.msi' -RepairFromSource
Start-ADTMsiProcess -Action Uninstall -ProductCode '{00000000-0000-0000-0000-000000000000}'"#,
        ),
        script(
            "Stubborn uninstalls",
            "Remove an uninstall entry left without its uninstaller",
            Phase::Post,
            r#"# An entry in Apps whose uninstaller is gone cannot be removed from there, and detection
# by name may still see it. Only entries whose uninstaller file is missing are removed; one
# with no uninstall command at all is left alone.
Get-ADTApplication -Name 'App' -NameMatch Exact -ApplicationType EXE | ForEach-Object {
    $uninstaller = if ($_.UninstallString -match '^\s*"([^"]+)"') { $Matches[1] } else { ($_.UninstallString -split '(?<=\.exe)\s', 2)[0] }
    if ($uninstaller -and -not (Test-Path -LiteralPath $uninstaller)) {
        Write-ADTLogEntry -Message "Removing the uninstall entry [$($_.DisplayName)]:[$uninstaller] is gone."
        Remove-Item -LiteralPath $_.PSPath -Recurse
    }
}"#,
        ),
        script(
            "Windows",
            "Allow the app through the firewall",
            Phase::Post,
            "# In a group of the package's own, so removing it never touches a rule the vendor or\n# another package made with the same name. A rule left from an earlier install is replaced.\nGet-NetFirewallRule -Name 'Vendor.App.In' -ErrorAction SilentlyContinue | Remove-NetFirewallRule\nNew-NetFirewallRule -Name 'Vendor.App.In' -DisplayName 'App' -Group 'App (package)' -Direction Inbound -Program \"$envProgramFiles\\Vendor\\App\\app.exe\" -Action Allow -Profile Domain,Private | Out-Null",
        ),
        script(
            "Windows",
            "Remove the firewall rule",
            Phase::Pre,
            "Get-NetFirewallRule -Group 'App (package)' -ErrorAction SilentlyContinue | Remove-NetFirewallRule",
        ),
        script(
            "Windows",
            "Create a Start menu shortcut",
            Phase::Post,
            r#"New-ADTShortcut -LiteralPath "$envCommonStartMenuPrograms\App.lnk" -TargetPath "$envProgramFiles\Vendor\App\app.exe""#,
        ),
        // PATH is added to and taken from, never set whole: setting it whole from a
        // package is how machines lose every other entry.
        script(
            "Windows",
            "Add a folder to the machine PATH",
            Phase::Post,
            r#"$folder = "$envProgramFiles\Vendor\App\bin"
# Read and written as it is stored: %SystemRoot% and the like stay in it.
$key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager\Environment', $true)
try {
    $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    if (($path -split ';') -notcontains $folder) {
        $key.SetValue('Path', ($path.TrimEnd(';') + ';' + $folder), 'ExpandString')
    }
} finally {
    $key.Dispose()
}
# Programs started from here on see the change.
Update-ADTDesktop"#,
        ),
        script(
            "Windows",
            "Remove a folder from the machine PATH",
            Phase::Post,
            r#"$folder = "$envProgramFiles\Vendor\App\bin"
# Read and written as it is stored: %SystemRoot% and the like stay in it.
$key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey('SYSTEM\CurrentControlSet\Control\Session Manager\Environment', $true)
try {
    $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $kept = ($path -split ';') | Where-Object { $_ -and $_ -ne $folder }
    $key.SetValue('Path', ($kept -join ';'), 'ExpandString')
} finally {
    $key.Dispose()
}
# Programs started from here on see the change.
Update-ADTDesktop"#,
        ),
        script(
            "Windows",
            "Turn off the app's own updater",
            Phase::Post,
            "# The vendor's update service and task; deployments keep the app current instead.\n# Not undone on uninstall: the service and task normally go with the app. If they stay,\n# set them back there (Set-Service -StartupType Automatic, Enable-ScheduledTask).\nGet-Service -Name 'AppUpdate' -ErrorAction SilentlyContinue | ForEach-Object {\n    Stop-Service -InputObject $_ -Force -ErrorAction SilentlyContinue\n    Set-Service -Name $_.Name -StartupType Disabled\n}\nGet-ScheduledTask -TaskName 'AppUpdate*' -ErrorAction SilentlyContinue | Disable-ScheduledTask | Out-Null",
        ),
        script(
            "Windows",
            "Disable a scheduled task",
            Phase::Post,
            "Get-ScheduledTask -TaskName 'App task' -ErrorAction SilentlyContinue | Disable-ScheduledTask | Out-Null",
        ),
        script(
            "Windows",
            "Import a certificate for the machine",
            Phase::Post,
            "# From SupportFiles into the machine's trusted root; remove it again on uninstall.\nImport-Certificate -FilePath \"$($adtSession.DirSupportFiles)\\company-root.cer\" -CertStoreLocation 'Cert:\\LocalMachine\\Root' | Out-Null",
        ),
        script(
            "Windows",
            "Remove the imported certificate",
            Phase::Post,
            "$thumbprint = 'THUMBPRINT'\nGet-ChildItem -Path 'Cert:\\LocalMachine\\Root' | Where-Object Thumbprint -eq $thumbprint | Remove-Item",
        ),
        script(
            "File types",
            "Register a file type for the app",
            Phase::Post,
            r#"# Registers the type for every user and adds the app to Open with. Windows 10 and 11 keep a
# user's own choice, so this becomes the default only where the user has none.
$extension = '.abc'
$progId = 'Vendor.App.abc'
$command = "`"$envProgramFiles\Vendor\App\app.exe`" `"%1`""
$classes = 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Classes'
foreach ($key in "$classes\$progId\shell\open\command", "$classes\$extension\OpenWithProgids") {
    if (-not (Test-Path -LiteralPath $key)) { New-Item -Path $key -Force | Out-Null }
}
Set-Item -LiteralPath "$classes\$progId" -Value 'App document'
Set-Item -LiteralPath "$classes\$progId\shell\open\command" -Value $command
New-ItemProperty -LiteralPath "$classes\$extension\OpenWithProgids" -Name $progId -Value '' -PropertyType String -Force | Out-Null
if (-not (Get-Item -LiteralPath "$classes\$extension").GetValue('')) {
    Set-Item -LiteralPath "$classes\$extension" -Value $progId
}
Update-ADTDesktop"#,
        ),
        script(
            "File types",
            "Remove the registered file type",
            Phase::Post,
            r#"$extension = '.abc'
$progId = 'Vendor.App.abc'
$classes = 'Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Classes'
Remove-ItemProperty -LiteralPath "$classes\$extension\OpenWithProgids" -Name $progId -ErrorAction SilentlyContinue
$key = Get-Item -LiteralPath "$classes\$extension" -ErrorAction SilentlyContinue
if ($key -and $key.GetValue('') -eq $progId) {
    Set-Item -LiteralPath "$classes\$extension" -Value ''
}
# Keys left empty go; anything another app put there stays.
foreach ($path in "$classes\$extension\OpenWithProgids", "$classes\$extension") {
    $key = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
    if ($key -and $key.SubKeyCount -eq 0 -and -not @($key.GetValueNames() | Where-Object { $_ -or $key.GetValue($_) }).Count) {
        Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    }
}
Remove-Item -LiteralPath "$classes\$progId" -Recurse -ErrorAction SilentlyContinue
Update-ADTDesktop"#,
        ),
        script(
            "File types",
            "Set default apps with a policy file",
            Phase::Post,
            r#"# Default apps from an XML exported on a reference machine with
# Dism /Online /Export-DefaultAppAssociations. Windows applies it at every sign-in, over the
# user's own choices. A machine has one such file: merge with the company's if it has one.
$xml = "$envProgramData\Vendor\App\DefaultAssociations.xml"
Copy-ADTFile -Path "$($adtSession.DirSupportFiles)\DefaultAssociations.xml" -Destination (Split-Path -Path $xml)
Set-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Policies\Microsoft\Windows\System' -Name 'DefaultAssociationsConfiguration' -Value $xml -Type String"#,
        ),
        script(
            "File types",
            "Remove the default apps policy",
            Phase::Post,
            r#"Remove-ADTRegistryKey -LiteralPath 'HKLM\SOFTWARE\Policies\Microsoft\Windows\System' -Name 'DefaultAssociationsConfiguration'
Remove-ADTFile -Path "$envProgramData\Vendor\App\DefaultAssociations.xml""#,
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
        .map(|f| {
            f.snippet
                .into_iter()
                .map(|mut s| {
                    // As the built-in ones: the step is described by its title.
                    if s.action
                        .description
                        .as_deref()
                        .is_none_or(|d| d.trim().is_empty())
                    {
                        s.action.description = Some(s.title.clone());
                    }
                    s
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_snippets_validate_cleanly() {
        let cat = adtwrap_catalog::get_or_latest(adtwrap_catalog::LATEST);
        for sn in builtin() {
            let diags = adtwrap_catalog::validate_action(cat, "snippet", &sn.action);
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
        assert_eq!(
            list[0].action.description.as_deref(),
            Some("Contoso licence file")
        );
    }
}
