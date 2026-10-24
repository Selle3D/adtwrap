//! `PerUser-<key>.ps1`: what each user gets in their own profile, run by Active Setup.
//!
//! A deployment runs as SYSTEM and cannot write a user's HKCU or profile as that user. The
//! deployment script copies this stub (and the files and installer it needs) to
//! `%ProgramFiles%\adtwrap\PerUser\<key>` and registers it with `Set-ADTActiveSetup`;
//! Windows then runs it once for each user at logon, as that user and without
//! administrator rights. `-Mode Install` writes the registry values, copies the files and
//! runs the installer, and keeps a receipt in `%LOCALAPPDATA%\adtwrap\PerUser\<key>.json`.
//! `-Mode Cleanup` removes what the receipt lists.
//!
//! The stub does not load the toolkit and keeps to cmdlets, operators and string methods,
//! so it also runs in Constrained Language mode. Every value from the project is a
//! single-quoted literal.

use adtwrap_types::{
    DetectionRule, ParamValue, PerUser, PerUserValue, Project, RegistryCheck, RegistryType,
    VersionOp,
};

use crate::ps::{BOM, comment, int_array, quote};
use crate::tagged::{Builder, Tagged};

/// Where the deployment script puts the stub and its files, under `%ProgramFiles%`.
pub const FOLDER: &str = r"adtwrap\PerUser";

/// The Active Setup key under `HKLM\SOFTWARE\Microsoft\Active Setup\Installed Components`.
pub const INSTALLED_COMPONENTS: &str = r"SOFTWARE\Microsoft\Active Setup\Installed Components";

/// `PerUser-<key>.ps1`.
pub fn stub_name(project: &Project) -> String {
    format!("PerUser-{}.ps1", project.per_user.key_for(&project.app))
}

/// The key the cleanup runs under after an uninstall.
pub fn cleanup_key(key: &str) -> String {
    format!("{key}_Cleanup")
}

/// Rules that find the Active Setup entry of this version: the way to detect a package
/// whose application only installs per user.
pub fn detection_rules(project: &Project) -> Vec<DetectionRule> {
    let key = format!(
        r"{INSTALLED_COMPONENTS}\{}",
        project.per_user.key_for(&project.app)
    );
    let Some(version) = PerUser::active_setup_version(&project.app) else {
        return Vec::new();
    };
    vec![
        DetectionRule::Registry {
            hive: "HKLM".into(),
            key: key.clone(),
            value: Some("Version".into()),
            check: RegistryCheck::StringEquals,
            data: Some(version),
            wow6432: false,
        },
        DetectionRule::Registry {
            hive: "HKLM".into(),
            key,
            value: Some("IsInstalled".into()),
            check: RegistryCheck::Integer(VersionOp::Equals),
            data: Some("1".into()),
            wow6432: false,
        },
    ]
}

const HEAD: &str = r#"param
(
    [ValidateSet('Install', 'Cleanup')]
    [System.String]$Mode = 'Install'
)

$ErrorActionPreference = 'Stop'
"#;

/// Everything both modes share. Only cmdlets, operators and methods of strings, so it runs
/// in Constrained Language mode too.
const HELPERS: &str = r#"
$ReceiptFolder = Join-Path -Path $env:LOCALAPPDATA -ChildPath 'adtwrap\PerUser'
$Receipt = Join-Path -Path $ReceiptFolder -ChildPath ($Key + '.json')
$LogFile = Join-Path -Path $env:TEMP -ChildPath ('adtwrap-PerUser-' + $Key + '.log')
$Done = @{ Values = @(); Keys = @(); Files = @(); Folders = @(); Installer = $false }

function Write-Log([System.String]$Message)
{
    $line = '{0} [{1}] {2}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Mode, $Message
    Add-Content -LiteralPath $LogFile -Value $line -Encoding UTF8 -ErrorAction SilentlyContinue
}

function Read-Receipt
{
    if (-not (Test-Path -LiteralPath $Receipt -PathType Leaf)) { return }
    $old = Get-Content -LiteralPath $Receipt -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($list in 'Values', 'Keys', 'Files', 'Folders')
    {
        if ($old.$list) { $script:Done[$list] = @($old.$list) }
    }
    if ($old.Installer) { $script:Done.Installer = $true }
}

function Write-Receipt
{
    if (-not (Test-Path -LiteralPath $ReceiptFolder)) { $null = New-Item -Path $ReceiptFolder -ItemType Directory -Force }
    ConvertTo-Json -InputObject $script:Done -Depth 4 | Set-Content -LiteralPath $Receipt -Encoding UTF8
}

function Add-Done([System.String]$List, [System.String]$Item)
{
    if ($script:Done[$List] -notcontains $Item) { $script:Done[$List] = @($script:Done[$List]) + $Item }
}

function New-RegistryKey([System.String]$Path)
{
    $parts = $Path.Split('\')
    $current = $parts[0]
    for ($i = 1; $i -lt $parts.Count; $i++)
    {
        if (-not $parts[$i]) { continue }
        $current = $current + '\' + $parts[$i]
        if (-not (Test-Path -LiteralPath $current))
        {
            $null = New-Item -Path $current
            Add-Done 'Keys' $current
        }
    }
}

function Set-RegistryValue([System.String]$Path, [System.String]$Name, [System.String]$Type, $Value)
{
    New-RegistryKey $Path
    $null = New-ItemProperty -LiteralPath $Path -Name $Name -PropertyType $Type -Value $Value -Force
    Write-Log ('set {0} {1}' -f $Path, $Name)
    $found = @($script:Done.Values | Where-Object { $_.Path -eq $Path -and $_.Name -eq $Name })
    if ($found.Count -eq 0) { $script:Done.Values = @($script:Done.Values) + @{ Path = $Path; Name = $Name } }
}

function Remove-RegistryValue([System.String]$Path, [System.String]$Name)
{
    if (-not (Test-Path -LiteralPath $Path)) { return }
    if ($null -eq (Get-ItemProperty -LiteralPath $Path -Name $Name -ErrorAction SilentlyContinue)) { return }
    if ($Name -eq '(default)')
    {
        # Remove-ItemProperty does not find the default value by that name.
        $null = & "$env:SystemRoot\System32\reg.exe" delete $Path.Replace('HKCU:\', 'HKCU\') /ve /f
    }
    else { Remove-ItemProperty -LiteralPath $Path -Name $Name }
    Write-Log ('removed {0} {1}' -f $Path, $Name)
}

function Remove-RegistryKey([System.String]$Path)
{
    if (-not (Test-Path -LiteralPath $Path)) { return }
    Remove-Item -LiteralPath $Path -Recurse -Force
    Write-Log ('removed {0}' -f $Path)
}

function Get-ProfileFolder([System.String]$Base)
{
    $shell = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders'
    switch ($Base)
    {
        'AppData' { return $env:APPDATA }
        'LocalAppData' { return $env:LOCALAPPDATA }
        'Profile' { return $env:USERPROFILE }
        'Desktop' { $name = 'Desktop' }
        'Documents' { $name = 'Personal' }
    }
    # The folder can be redirected, to OneDrive say; PowerShell expands the value.
    $folder = (Get-ItemProperty -LiteralPath $shell -Name $name -ErrorAction SilentlyContinue).$name
    if (-not $folder) { $folder = Join-Path -Path $env:USERPROFILE -ChildPath $Base }
    return $folder
}

function New-Folder([System.String]$Path)
{
    if (Test-Path -LiteralPath $Path) { return }
    $at = $Path.LastIndexOf('\')
    if ($at -gt 0) { New-Folder $Path.Substring(0, $at) }
    $null = New-Item -Path $Path -ItemType Directory
    Add-Done 'Folders' $Path
}

function Copy-ProfileFile([System.String]$Source, [System.String]$Name, [System.String]$Base, [System.String]$Destination, [System.Boolean]$Overwrite)
{
    $from = Join-Path -Path $PSScriptRoot -ChildPath ('files\' + $Source)
    $folder = Get-ProfileFolder $Base
    if ($Destination) { $folder = Join-Path -Path $folder -ChildPath $Destination }
    New-Folder $folder
    $to = Join-Path -Path $folder -ChildPath $Name
    if (-not $Overwrite -and (Test-Path -LiteralPath $to))
    {
        Write-Log ('kept {0}' -f $to)
        return
    }
    Copy-Item -LiteralPath $from -Destination $to -Force
    Write-Log ('copied {0}' -f $to)
    Add-Done 'Files' $to
}

function Install-PerUser([System.String]$File, [System.String]$Arguments, [System.Int64[]]$SuccessCodes)
{
    $path = Join-Path -Path $PSScriptRoot -ChildPath ('installer\' + $File)
    Write-Log ('running {0} {1}' -f $path, $Arguments)
    $script:Done.Installer = $true
    if ($Arguments) { $p = Start-Process -FilePath $path -ArgumentList $Arguments -Wait -PassThru }
    else { $p = Start-Process -FilePath $path -Wait -PassThru }
    Write-Log ('{0} ended with {1}' -f $File, $p.ExitCode)
    if ($SuccessCodes -notcontains $p.ExitCode) { throw ('{0} ended with {1}' -f $File, $p.ExitCode) }
}

function Uninstall-PerUser([System.String]$Name, [System.String]$Arguments)
{
    $failed = $false
    # The display name exactly, unless the name is a pattern with * or ?.
    $pattern = $Name.Contains('*') -or $Name.Contains('?')
    $entries = @(Get-ChildItem -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
        ForEach-Object { Get-ItemProperty -LiteralPath $_.PSPath } |
        Where-Object { $_.DisplayName -and (($pattern -and $_.DisplayName -like $Name) -or (-not $pattern -and $_.DisplayName -eq $Name)) })
    if ($entries.Count -eq 0) { Write-Log ('no uninstaller found for {0}' -f $Name) }
    foreach ($entry in $entries)
    {
        $command = $entry.QuietUninstallString
        if (-not $command) { $command = $entry.UninstallString }
        if (-not $command) { continue }
        $command = $command.Trim()
        if ($command.StartsWith('"'))
        {
            $end = $command.IndexOf('"', 1)
            if ($end -lt 0) { $end = $command.Length }
            $exe = $command.Substring(1, $end - 1)
            $rest = ''
            if ($end -lt $command.Length) { $rest = $command.Substring($end + 1).Trim() }
        }
        else
        {
            $at = $command.ToLowerInvariant().IndexOf('.exe')
            if ($at -lt 0) { $at = $command.Length - 4 }
            $exe = $command.Substring(0, $at + 4)
            $rest = $command.Substring($at + 4).Trim()
        }
        $all = $Arguments
        if ($exe.ToLowerInvariant().EndsWith('msiexec.exe'))
        {
            # An MSI registers /I, which opens maintenance; /X removes it.
            $rest = $rest -replace '(?i)/I\s*\{', '/X{'
            if (-not $all) { $all = '/qn' }
        }
        $all = ($rest + ' ' + $all).Trim()
        Write-Log ('running {0} {1}' -f $exe, $all)
        if ($all) { $p = Start-Process -FilePath $exe -ArgumentList $all -Wait -PassThru }
        else { $p = Start-Process -FilePath $exe -Wait -PassThru }
        Write-Log ('the uninstaller ended with {0}' -f $p.ExitCode)
        if (@(0, 1641, 3010) -notcontains $p.ExitCode) { $failed = $true }
    }
    return -not $failed
}

function Remove-IfEmpty([System.String]$Path, [System.Boolean]$Registry)
{
    if (-not (Test-Path -LiteralPath $Path)) { return }
    if ($Registry)
    {
        $item = Get-Item -LiteralPath $Path
        if ($item.SubKeyCount -gt 0 -or $item.ValueCount -gt 0) { return }
    }
    elseif (@(Get-ChildItem -LiteralPath $Path -Force).Count -gt 0) { return }
    Remove-Item -LiteralPath $Path -Force
    Write-Log ('removed {0}' -f $Path)
}

function Invoke-Cleanup
{
    $ok = $true
    if ($script:Done.Installer) { $ok = Uninstall-PerUser -Name $UninstallName -Arguments $UninstallArguments }
    foreach ($value in $script:Done.Values) { Remove-RegistryValue $value.Path $value.Name }
    foreach ($file in $script:Done.Files)
    {
        if (Test-Path -LiteralPath $file -PathType Leaf)
        {
            Remove-Item -LiteralPath $file -Force
            Write-Log ('removed {0}' -f $file)
        }
    }
    # Deepest first, and only what nothing else has been put in since.
    foreach ($key in @($script:Done.Keys | Sort-Object -Property Length -Descending)) { Remove-IfEmpty $key $true }
    foreach ($folder in @($script:Done.Folders | Sort-Object -Property Length -Descending)) { Remove-IfEmpty $folder $false }
    if (-not $ok)
    {
        # The application is still there: a later cleanup tries its uninstaller again.
        $script:Done = @{ Values = @(); Keys = @(); Files = @(); Folders = @(); Installer = $true }
        Write-Receipt
        return $false
    }
    if (Test-Path -LiteralPath $Receipt) { Remove-Item -LiteralPath $Receipt -Force }
    Remove-IfEmpty $ReceiptFolder $false
    Remove-IfEmpty (Join-Path -Path $env:LOCALAPPDATA -ChildPath 'adtwrap') $false
    return $true
}
"#;

const RUN: &str = r#"
try
{
    Write-Log ('{0} in {1}' -f $PSCommandPath, $ExecutionContext.SessionState.LanguageMode)
    Read-Receipt
    if ($Mode -eq 'Install')
    {
        Install-Settings
        Write-Receipt
    }
    elseif (-not (Invoke-Cleanup))
    {
        throw 'the uninstaller did not succeed'
    }
    Write-Log 'done'
    exit 0
}
catch
{
    Write-Log ('failed: {0}' -f $_.Exception.Message)
    # What was done before the error is listed, so a cleanup can still remove it.
    if ($Mode -eq 'Install') { Write-Receipt }
    exit 1
}
"#;

/// The fields the key is made from: its own, or the vendor and name when it is empty.
fn key_source(pu: &PerUser) -> Vec<&'static str> {
    if pu.key.trim().is_empty() {
        vec!["per_user.key", "app.vendor", "app.name"]
    } else {
        vec!["per_user.key"]
    }
}

/// `lines` with the fields of the key on every line that shows it.
fn with_key_source(
    project: &Project,
    mut lines: Vec<(String, Vec<String>)>,
) -> Vec<(String, Vec<String>)> {
    let source = key_source(&project.per_user);
    for (_, keys) in &mut lines {
        if keys.iter().any(|k| k == "per_user.key") {
            for s in &source {
                if !keys.iter().any(|k| k == s) {
                    keys.push(s.to_string());
                }
            }
        }
    }
    lines
}

/// The stub with its byte order mark and CRLF line ends, saying which field wrote each line.
pub fn render_tagged(project: &Project, generator: &str) -> Tagged {
    let a = &project.app;
    let pu = &project.per_user;
    let key_fields = key_source(pu);
    let key = pu.key_for(a);
    let crlf = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
    let mut out = Builder::new();
    out.push(BOM.encode_utf8(&mut [0; 4]));
    out.push_keys(
        &format!(
            "# Per-user part of {} {} {}, generated by {}.\r\n",
            comment(&a.vendor),
            comment(&a.name),
            comment(&a.version),
            comment(generator)
        ),
        &["app.vendor", "app.name", "app.version"],
    );
    out.push_keys(
        &format!(
            "# Active Setup runs this once for each user at logon, as that user (key {key}). -Mode Cleanup\r\n"
        ),
        &key_fields,
    );
    out.push(&crlf(
        "# removes what it put in the profile, as listed in the user's receipt.\n",
    ));
    out.push(&crlf(HEAD));
    out.push_keys(&format!("$Key = {}\r\n", quote(&key)), &key_fields);
    let installer = pu.installer.as_ref();
    let uninstall_name = installer
        .map(|i| i.uninstall_name.trim())
        .filter(|n| !n.is_empty())
        .unwrap_or(a.name.as_str());
    out.push_keys(
        &format!("$UninstallName = {}\r\n", quote(uninstall_name)),
        &[
            "per_user.installer",
            "per_user.installer.uninstall_name",
            "app.name",
        ],
    );
    out.push_keys(
        &format!(
            "$UninstallArguments = {}\r\n",
            quote(installer.map_or("", |i| i.uninstall_arguments.as_str()))
        ),
        &[
            "per_user.installer",
            "per_user.installer.uninstall_arguments",
        ],
    );
    out.push(&crlf(HELPERS));

    out.push("\r\nfunction Install-Settings\r\n{\r\n");
    let mut any = false;
    for (i, v) in pu.registry.iter().enumerate() {
        let at = format!("per_user.registry[{i}]");
        let keys = [
            at.clone(),
            format!("{at}.key"),
            format!("{at}.name"),
            format!("{at}.type"),
            format!("{at}.value"),
            format!("{at}.delete"),
        ];
        out.push_keys(&format!("    {}\r\n", registry_line(v)), &keys);
        any = true;
    }
    for (i, f) in pu.files.iter().enumerate() {
        let at = format!("per_user.files[{i}]");
        let source = f.source.trim().replace('/', "\\");
        let source = source.trim_matches('\\');
        let name = source.rsplit('\\').next().unwrap_or(source);
        let destination = f.destination.trim().replace('/', "\\");
        let line = format!(
            "    Copy-ProfileFile -Source {} -Name {} -Base {} -Destination {} -Overwrite {}\r\n",
            quote(source),
            quote(name),
            quote(f.base.as_str()),
            quote(destination.trim_matches('\\')),
            if f.overwrite { "$true" } else { "$false" }
        );
        let keys = [
            at.clone(),
            format!("{at}.source"),
            format!("{at}.base"),
            format!("{at}.destination"),
            format!("{at}.overwrite"),
        ];
        out.push_keys(&line, &keys);
        any = true;
    }
    if let Some(inst) = installer {
        let line = format!(
            "    Install-PerUser -File {} -Arguments {} -SuccessCodes {}\r\n",
            quote(inst.file.trim()),
            quote(&inst.arguments),
            int_array(&inst.success_exit_codes)
        );
        out.push_keys(
            &line,
            &[
                "per_user.installer",
                "per_user.installer.file",
                "per_user.installer.arguments",
                "per_user.installer.success_exit_codes",
            ],
        );
        any = true;
    }
    if !any {
        out.push("    Write-Log 'nothing to do'\r\n");
    }
    out.push("}\r\n");
    out.push(&crlf(RUN));
    out.finish()
}

/// [`render_tagged`]'s text.
pub fn render(project: &Project, generator: &str) -> String {
    render_tagged(project, generator).text
}

fn registry_line(v: &PerUserValue) -> String {
    let path = quote(&format!(
        r"HKCU:\{}",
        v.hkcu_key().unwrap_or_else(|| v.key.trim().to_string())
    ));
    let name = if v.name.is_empty() {
        "(default)"
    } else {
        v.name.as_str()
    };
    if v.delete {
        return if v.name.is_empty() {
            format!("Remove-RegistryKey {path}")
        } else {
            format!("Remove-RegistryValue {path} {}", quote(name))
        };
    }
    if v.kind == RegistryType::Key {
        return format!("New-RegistryKey {path}");
    }
    format!(
        "Set-RegistryValue -Path {path} -Name {} -Type {} -Value {}",
        quote(name),
        quote(v.kind.as_str()),
        registry_value(v.kind, v.value.as_ref())
    )
}

/// The value as a PowerShell literal of the registry type. Validation reports a value that
/// does not fit its type; here it becomes the type's empty value.
pub(crate) fn registry_value(kind: RegistryType, value: Option<&ParamValue>) -> String {
    match kind {
        RegistryType::String | RegistryType::ExpandString | RegistryType::Key => {
            quote(&value.map(text).unwrap_or_default())
        }
        RegistryType::MultiString => {
            let items: Vec<String> = match value {
                Some(ParamValue::Array(items)) => items.iter().map(text).collect(),
                Some(v) => text(v)
                    .split(['\r', '\n'])
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                None => Vec::new(),
            };
            format!(
                "@({})",
                items
                    .iter()
                    .map(|s| quote(s))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        RegistryType::DWord => {
            // Written as the signed number of its bits, which the registry stores as is.
            let n = as_value(value)
                .integer()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            (n as i32).to_string()
        }
        RegistryType::QWord => as_value(value).integer().unwrap_or(0).to_string(),
        RegistryType::Binary => {
            let bytes = as_value(value).bytes().unwrap_or_default();
            format!(
                "([byte[]]@({}))",
                bytes
                    .iter()
                    .map(|b| format!("0x{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// A value alone, to read it as [`PerUserValue`] does.
fn as_value(value: Option<&ParamValue>) -> PerUserValue {
    PerUserValue {
        value: value.cloned(),
        ..Default::default()
    }
}

fn text(v: &ParamValue) -> String {
    match v {
        ParamValue::String(s) => s.clone(),
        ParamValue::Bool(b) => b.to_string(),
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => f.to_string(),
        ParamValue::Array(items) => items.iter().map(text).collect::<Vec<_>>().join("\n"),
    }
}

/// `Set-ADTActiveSetup` for the entry `key` that runs the stub in `mode`. The entry runs
/// Windows PowerShell 5.1 from System32 by its path, whatever host the deployment runs in:
/// with a `.ps1` the toolkit would write the path of its own host, which is `pwsh.exe` with
/// the launcher's `/Core` and the 32-bit one with `/32`.
fn register(project: &Project, mode: &str, key: &str) -> String {
    format!(
        r#"Set-ADTActiveSetup -StubExePath $adtPowerShell -Arguments "-ExecutionPolicy Bypass -NoProfile -NoLogo -WindowStyle Hidden -File `"$adtPerUser\{}`" -Mode {mode}" -Key {} -Description {} -Version {}"#,
        stub_name(project),
        quote(key),
        quote(&project.app.name),
        quote(&PerUser::active_setup_version(&project.app).unwrap_or_default())
    )
}

/// `$adtPowerShell`, the host every entry runs the stub in.
const POWERSHELL: &str = r"$adtPowerShell = Join-Path -Path $envSystemRoot -ChildPath 'System32\WindowsPowerShell\v1.0\powershell.exe'";

/// The lines the deployment script runs at the end of Post-Install, and of Post-Repair to
/// put back what went missing: the stub and its files to `%ProgramFiles%`, and the Active
/// Setup entry, which also runs the stub for the signed-in user now unless they have this
/// version already. Returns `(text, field keys)` per line, without indentation.
pub fn install_lines(project: &Project) -> Vec<(String, Vec<String>)> {
    let pu = &project.per_user;
    let key = pu.key_for(&project.app);
    let stub = stub_name(project);
    let k = |keys: &[&str]| keys.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut out = vec![
        (
            format!(
                "## Per-user part: Active Setup runs {} once for each user at logon, as that user; the signed-in user gets it now unless they have this version.",
                comment(&stub)
            ),
            k(&["per_user", "per_user.key"]),
        ),
        (
            format!(
                "Set-ADTActiveSetup -Key {} -PurgeActiveSetupKey",
                quote(&cleanup_key(&key))
            ),
            k(&["per_user", "per_user.key"]),
        ),
        (
            format!(
                "$adtPerUser = Join-Path -Path $envProgramFiles -ChildPath {}",
                quote(&format!(r"{FOLDER}\{key}"))
            ),
            k(&["per_user", "per_user.key"]),
        ),
        (
            "Remove-ADTFolder -Path $adtPerUser".into(),
            k(&["per_user"]),
        ),
        // Set-ADTActiveSetup copies a stub from Files only when the stub is what it runs. A
        // key with a dot would look like a file to Copy-ADTFile, so the folder comes first.
        ("New-ADTFolder -Path $adtPerUser".into(), k(&["per_user"])),
        (
            format!(
                "Copy-ADTFile -Path (Join-Path -Path $adtSession.DirFiles -ChildPath {}) -Destination $adtPerUser",
                quote(&stub)
            ),
            k(&["per_user", "per_user.key"]),
        ),
        (POWERSHELL.into(), k(&["per_user"])),
    ];
    if !pu.files.is_empty() {
        out.push((
            r#"Copy-ADTFile -Path "$($adtSession.DirSupportFiles)\PerUser\*" -Destination "$adtPerUser\files" -Recurse"#
                .into(),
            k(&["per_user", "per_user.files"]),
        ));
    }
    if let Some(inst) = &pu.installer {
        // An installer in a folder of Files takes the whole folder along, for the files
        // beside it, and keeps the path the stub runs it by.
        let file = inst.file.trim().replace('/', "\\");
        let line = match file.rsplit_once('\\') {
            Some((folder, _)) => format!(
                r#"Copy-ADTFile -Path (Join-Path -Path $adtSession.DirFiles -ChildPath {}) -Destination (Join-Path -Path $adtPerUser -ChildPath {}) -Recurse"#,
                quote(&format!(r"{folder}\*")),
                quote(&format!(r"installer\{folder}"))
            ),
            None => format!(
                r#"Copy-ADTFile -Path (Join-Path -Path $adtSession.DirFiles -ChildPath {}) -Destination "$adtPerUser\installer""#,
                quote(&file)
            ),
        };
        out.push((
            line,
            k(&["per_user", "per_user.installer", "per_user.installer.file"]),
        ));
    }
    let keys = k(&[
        "per_user",
        "per_user.key",
        "app.name",
        "app.version",
        "app.revision",
    ]);
    // A stub that fails for the signed-in user fails only that profile, which tries again
    // at its next logon; the deployment fails only when the entry was not written.
    out.extend(guarded(register(project, "Install", &key), &key, keys));
    with_key_source(project, out)
}

/// `call` in a try/catch that rethrows unless the HKLM entry `key` was written.
fn guarded(call: String, key: &str, keys: Vec<String>) -> Vec<(String, Vec<String>)> {
    let entry = quote(&format!(r"HKLM:\{INSTALLED_COMPONENTS}\{key}"));
    [
        "try".to_string(),
        "{".to_string(),
        format!("    {call}"),
        "}".to_string(),
        "catch".to_string(),
        "{".to_string(),
        format!("    if (-not (Test-Path -LiteralPath {entry})) {{ throw }}"),
        "    Write-ADTLogEntry -Message \"The per-user part did not complete for the signed-in user; it runs again at their next logon. $($_.Exception.Message)\" -Severity 2".to_string(),
        "}".to_string(),
    ]
    .into_iter()
    .map(|l| (l, keys.clone()))
    .collect()
}

/// The lines at the start of Post-Uninstallation: the entry goes, from HKLM and every profile,
/// and with cleanup on a `<key>_Cleanup` entry runs the stub's cleanup for each user at
/// their next logon. Without it the stub's folder goes too.
pub fn uninstall_lines(project: &Project) -> Vec<(String, Vec<String>)> {
    let pu = &project.per_user;
    let key = pu.key_for(&project.app);
    let k = |keys: &[&str]| keys.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let both = || k(&["per_user", "per_user.cleanup_on_uninstall"]);
    let mut out = vec![
        (
            if pu.cleanup_on_uninstall {
                "## Per-user part: no more runs at logon; each user's profile is cleaned at their next logon.".to_string()
            } else {
                "## Per-user part: no more runs at logon; what it put in the users' profiles stays."
                    .to_string()
            },
            both(),
        ),
        (
            format!(
                "Set-ADTActiveSetup -Key {} -PurgeActiveSetupKey",
                quote(&key)
            ),
            k(&["per_user", "per_user.key"]),
        ),
        (
            format!(
                "$adtPerUser = Join-Path -Path $envProgramFiles -ChildPath {}",
                quote(&format!(r"{FOLDER}\{key}"))
            ),
            k(&["per_user", "per_user.key"]),
        ),
    ];
    if pu.cleanup_on_uninstall {
        let mut keys = both();
        keys.extend(k(&[
            "per_user.key",
            "app.name",
            "app.version",
            "app.revision",
        ]));
        // At the next logon, the signed-in user's too: a newer version installed before then
        // removes the entry, and nothing it would keep is cleaned away.
        out.push((POWERSHELL.into(), both()));
        out.push((
            format!(
                "{} -NoExecuteForCurrentUser",
                register(project, "Cleanup", &cleanup_key(&key))
            ),
            keys.clone(),
        ));
        // With -NoExecuteForCurrentUser the toolkit leaves the entry's name empty, and
        // Windows shows "Setting up personalized settings for: " with nothing after it.
        out.push((
            format!(
                "Set-ADTRegistryKey -Key {} -Name '(Default)' -Value {}",
                quote(&format!(
                    r"HKLM:\{INSTALLED_COMPONENTS}\{}",
                    cleanup_key(&key)
                )),
                quote(&project.app.name)
            ),
            keys,
        ));
        // The cleanup needs only the stub.
        for folder in ["files", "installer"] {
            out.push((
                format!(
                    "Remove-ADTFolder -Path (Join-Path -Path $adtPerUser -ChildPath '{folder}')"
                ),
                both(),
            ));
        }
    } else {
        out.push(("Remove-ADTFolder -Path $adtPerUser".into(), both()));
    }
    with_key_source(project, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::{App, PerUserFile, PerUserInstaller, ProfileFolder};

    fn project() -> Project {
        let mut p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        p.per_user.registry = vec![
            PerUserValue {
                key: r"Software\7-Zip\Options".into(),
                name: "ContextMenu".into(),
                kind: RegistryType::DWord,
                value: Some(ParamValue::Int(0x8000_0001)),
                ..Default::default()
            },
            PerUserValue {
                key: r"HKCU\Software\7-Zip\FM".into(),
                name: "Theme".into(),
                value: Some("Dark".into()),
                ..Default::default()
            },
            PerUserValue {
                key: r"Software\7-Zip\Old".into(),
                delete: true,
                ..Default::default()
            },
        ];
        p.per_user.files = vec![PerUserFile {
            source: "7zFM.ini".into(),
            base: ProfileFolder::AppData,
            destination: "7-Zip".into(),
            overwrite: false,
        }];
        p
    }

    #[test]
    fn versions_take_the_revision_last() {
        let app = |v: &str, r: &str| {
            let mut a = App::new("V", "N", v);
            a.revision = r.into();
            a
        };
        assert_eq!(
            PerUser::active_setup_version(&app("24.09", "01")).as_deref(),
            Some("24,9,0,1")
        );
        assert_eq!(
            PerUser::active_setup_version(&app("1.2.3.4", "02")).as_deref(),
            Some("1,2,3,402")
        );
        assert_eq!(
            PerUser::active_setup_version(&app("8", "1")).as_deref(),
            Some("8,0,0,1")
        );
        for (v, r) in [
            ("24.09b", "01"),
            ("1.2.3.4.5", "01"),
            ("1.0", "a"),
            ("", "01"),
        ] {
            assert_eq!(PerUser::active_setup_version(&app(v, r)), None, "{v} {r}");
        }
    }

    #[test]
    fn keys_are_plain_and_stay_across_versions() {
        let p = project();
        assert_eq!(p.per_user.key_for(&p.app), "Igor_Pavlov_7-Zip");
        let mut q = p.clone();
        q.app.version = "25.01".into();
        assert_eq!(q.per_user.key_for(&q.app), "Igor_Pavlov_7-Zip");
        q.per_user.key = "Contoso App';iex".into();
        assert_eq!(q.per_user.key_for(&q.app), "Contoso_App_iex");
        assert_eq!(stub_name(&p), "PerUser-Igor_Pavlov_7-Zip.ps1");
    }

    #[test]
    fn hkcu_keys_lose_their_hive() {
        let v = |k: &str| PerUserValue {
            key: k.into(),
            ..Default::default()
        };
        assert_eq!(
            v(r"HKEY_CURRENT_USER\Software\X").hkcu_key().as_deref(),
            Some(r"Software\X")
        );
        assert_eq!(
            v(r"HKCU:\Software\X\").hkcu_key().as_deref(),
            Some(r"Software\X")
        );
        assert_eq!(v("Software/X").hkcu_key().as_deref(), Some(r"Software\X"));
        assert_eq!(v(r"HKLM\Software\X").hkcu_key(), None);
        assert_eq!(v(r"HKEY_LOCAL_MACHINE\Software\X").hkcu_key(), None);
    }

    #[test]
    fn values_render_as_their_type() {
        let p = project();
        let text = render(&p, "adtwrap 0.3.0");
        assert!(text.starts_with('\u{feff}'));
        assert!(!text.replace("\r\n", "").contains('\n'), "CRLF only");
        for line in [
            r"    Set-RegistryValue -Path 'HKCU:\Software\7-Zip\Options' -Name 'ContextMenu' -Type 'DWord' -Value -2147483647",
            r"    Set-RegistryValue -Path 'HKCU:\Software\7-Zip\FM' -Name 'Theme' -Type 'String' -Value 'Dark'",
            r"    Remove-RegistryKey 'HKCU:\Software\7-Zip\Old'",
            "    Copy-ProfileFile -Source '7zFM.ini' -Name '7zFM.ini' -Base 'AppData' -Destination '7-Zip' -Overwrite $false",
            "$Key = 'Igor_Pavlov_7-Zip'",
            "$UninstallName = '7-Zip'",
        ] {
            assert!(text.lines().any(|l| l == line), "{line}\n{text}");
        }
        assert_eq!(
            registry_value(
                RegistryType::Binary,
                Some(&ParamValue::String("de,ad be EF".into()))
            ),
            "([byte[]]@(0xDE, 0xAD, 0xBE, 0xEF))"
        );
        assert_eq!(
            registry_value(
                RegistryType::MultiString,
                Some(&ParamValue::Array(vec!["a".into(), "b'".into()]))
            ),
            "@('a', 'b''')"
        );
        assert_eq!(
            registry_value(RegistryType::QWord, Some(&ParamValue::from("0x10"))),
            "16"
        );
    }

    #[test]
    fn hostile_values_stay_data() {
        let mut p = project();
        let hostile = "X’;iex('calc');’ $env:TEMP `n ÅÄÖ";
        p.app.vendor = hostile.into();
        p.app.name = hostile.into();
        p.per_user.registry[1].value = Some(hostile.into());
        p.per_user.registry[1].name = hostile.into();
        p.per_user.registry[1].key = format!(r"Software\{hostile}");
        p.per_user.files[0].source = format!("{hostile}.ini");
        p.per_user.files[0].destination = hostile.into();
        p.per_user.installer = Some(PerUserInstaller {
            file: format!("{hostile}.exe"),
            arguments: hostile.into(),
            uninstall_name: hostile.into(),
            uninstall_arguments: hostile.into(),
            ..Default::default()
        });
        let text = render(&p, "t");
        let Some(parsed) = crate::ps::parsed::parse(&text) else {
            return;
        };
        assert_eq!(parsed.errors, Vec::<String>::new());
        assert!(
            !parsed
                .commands
                .iter()
                .any(|c| c.eq_ignore_ascii_case("iex")),
            "{:?}",
            parsed.commands
        );
        assert!(parsed.strings.iter().any(|s| s == hostile));
        assert!(
            parsed
                .strings
                .iter()
                .any(|s| *s == format!("{hostile}.exe"))
        );

        let mut script = String::from(BOM);
        for (l, _) in install_lines(&p).into_iter().chain(uninstall_lines(&p)) {
            script.push_str(&l);
            script.push_str("\r\n");
        }
        let parsed = crate::ps::parsed::parse(&script).unwrap();
        assert_eq!(parsed.errors, Vec::<String>::new());
        assert!(
            !parsed
                .commands
                .iter()
                .any(|c| c.eq_ignore_ascii_case("iex"))
        );
    }

    #[test]
    fn the_deployment_lines_register_the_stub() {
        let p = project();
        let lines: Vec<String> = install_lines(&p).into_iter().map(|(l, _)| l).collect();
        // Inside a try/catch that fails the deployment only when the entry is missing.
        let register = lines
            .iter()
            .position(|l| l == r#"    Set-ADTActiveSetup -StubExePath $adtPowerShell -Arguments "-ExecutionPolicy Bypass -NoProfile -NoLogo -WindowStyle Hidden -File `"$adtPerUser\PerUser-Igor_Pavlov_7-Zip.ps1`" -Mode Install" -Key 'Igor_Pavlov_7-Zip' -Description '7-Zip' -Version '24,9,0,1'"#)
            .unwrap_or_else(|| panic!("{lines:#?}"));
        // Windows PowerShell from System32, whatever host the deployment runs in.
        let host = r"$adtPowerShell = Join-Path -Path $envSystemRoot -ChildPath 'System32\WindowsPowerShell\v1.0\powershell.exe'";
        assert!(lines[..register].iter().any(|l| l == host), "{lines:#?}");
        // The toolkit copies the stub only when it runs it itself.
        let copy = r"Copy-ADTFile -Path (Join-Path -Path $adtSession.DirFiles -ChildPath 'PerUser-Igor_Pavlov_7-Zip.ps1') -Destination $adtPerUser";
        let at = |l: &str| {
            lines.iter().position(|x| x == l).unwrap_or_else(|| {
                panic!(
                    "{l}
{lines:#?}"
                )
            })
        };
        assert!(at("Remove-ADTFolder -Path $adtPerUser") < at("New-ADTFolder -Path $adtPerUser"));
        assert!(at("New-ADTFolder -Path $adtPerUser") < at(copy) && at(copy) < register);
        assert_eq!(lines[register - 2], "try");
        assert!(lines[register + 4].contains(
            r"Test-Path -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Active Setup\Installed Components\Igor_Pavlov_7-Zip'"
        ) && lines[register + 4].ends_with("{ throw }"));
        assert!(lines.contains(
            &"Set-ADTActiveSetup -Key 'Igor_Pavlov_7-Zip_Cleanup' -PurgeActiveSetupKey".to_string()
        ));
        assert!(lines.iter().any(|l| l.contains(r"\PerUser\*")));
        assert!(!lines.iter().any(|l| l.contains("installer")));

        let un: Vec<String> = uninstall_lines(&p).into_iter().map(|(l, _)| l).collect();
        assert!(un.contains(
            &"Set-ADTActiveSetup -Key 'Igor_Pavlov_7-Zip' -PurgeActiveSetupKey".to_string()
        ));
        // The cleanup waits for each user's next logon, the signed-in user's too.
        assert!(
            un.iter()
                .any(|l| l.contains("-Key 'Igor_Pavlov_7-Zip_Cleanup'")
                    && l.contains("-Mode Cleanup")
                    && l.contains("-StubExePath $adtPowerShell")
                    && l.ends_with("-NoExecuteForCurrentUser"))
        );
        let cleanup = un.iter().position(|l| l.contains("-Mode Cleanup")).unwrap();
        assert!(un[..cleanup].iter().any(|l| l == host), "{un:#?}");
        // The entry gets the name the toolkit leaves out with -NoExecuteForCurrentUser.
        assert_eq!(
            un[cleanup + 1],
            r"Set-ADTRegistryKey -Key 'HKLM:\SOFTWARE\Microsoft\Active Setup\Installed Components\Igor_Pavlov_7-Zip_Cleanup' -Name '(Default)' -Value '7-Zip'"
        );
        // It keeps the stub and drops what only the install needed.
        assert!(!un.iter().any(|l| l == "Remove-ADTFolder -Path $adtPerUser"));
        assert!(un.iter().any(|l| l.contains("-ChildPath 'installer'")));

        // An installer in a folder of Files brings the folder along, to the path the stub uses.
        let mut q = p.clone();
        q.per_user.installer = Some(PerUserInstaller {
            file: r"VSCode\UserSetup.exe".into(),
            ..Default::default()
        });
        let lines: Vec<String> = install_lines(&q).into_iter().map(|(l, _)| l).collect();
        assert!(lines.contains(&r"Copy-ADTFile -Path (Join-Path -Path $adtSession.DirFiles -ChildPath 'VSCode\*') -Destination (Join-Path -Path $adtPerUser -ChildPath 'installer\VSCode') -Recurse".to_string()), "{lines:#?}");

        let mut q = p.clone();
        q.per_user.cleanup_on_uninstall = false;
        let un: Vec<String> = uninstall_lines(&q).into_iter().map(|(l, _)| l).collect();
        assert!(un.iter().any(|l| l.starts_with("Remove-ADTFolder")));
        assert!(!un.iter().any(|l| l.contains("_Cleanup")));
    }

    #[test]
    fn every_line_an_edit_changes_in_the_stub_is_in_its_field() {
        type Edit = fn(&mut Project);
        let edits: &[(&str, Edit)] = &[
            ("app.vendor", |p| p.app.vendor = "Pavlov".into()),
            ("app.name", |p| p.app.name = "7z".into()),
            ("app.version", |p| p.app.version = "25.0".into()),
            ("per_user.key", |p| p.per_user.key = "Contoso".into()),
            ("per_user.registry[0].value", |p| {
                p.per_user.registry[0].value = Some(2.into())
            }),
            ("per_user.registry[1].name", |p| {
                p.per_user.registry[1].name = "Mode".into()
            }),
            ("per_user.registry[1].type", |p| {
                p.per_user.registry[1].kind = RegistryType::ExpandString
            }),
            ("per_user.registry[2].delete", |p| {
                p.per_user.registry[2].delete = false
            }),
            ("per_user.files[0].base", |p| {
                p.per_user.files[0].base = ProfileFolder::Documents
            }),
            ("per_user.files[0].overwrite", |p| {
                p.per_user.files[0].overwrite = true
            }),
            ("per_user.installer", |p| {
                p.per_user.installer = Some(PerUserInstaller {
                    file: "Setup.exe".into(),
                    ..Default::default()
                })
            }),
        ];
        let base = project();
        let before = render_tagged(&base, "t");
        for (key, edit) in edits {
            let mut p = base.clone();
            edit(&mut p);
            let after = render_tagged(&p, "t");
            assert_ne!(before.text, after.text, "{key}");
            for (old, new) in [(&before, &after), (&after, &before)] {
                let text: Vec<&str> = new.text.lines().collect();
                for n in crate::tagged::changed_lines(&old.text, &new.text) {
                    if text[n - 1].trim().is_empty() {
                        continue;
                    }
                    assert!(
                        new.fields
                            .iter()
                            .any(|f| f.key == *key && (f.start..=f.end).contains(&n)),
                        "{key}: line {n} `{}`",
                        text[n - 1]
                    );
                }
            }
        }
    }

    #[test]
    fn detection_finds_the_entry_of_this_version() {
        let p = project();
        let rules = detection_rules(&p);
        assert_eq!(rules.len(), 2);
        assert!(matches!(
            &rules[0],
            DetectionRule::Registry { key, data: Some(d), .. }
                if key.ends_with(r"Installed Components\Igor_Pavlov_7-Zip") && d == "24,9,0,1"
        ));
    }

    /// Runs the stub for real against this user's HKCU and LocalAppData: install, the
    /// receipt, cleanup, and nothing left behind; in Full and in Constrained Language mode.
    #[test]
    fn the_stub_installs_and_cleans_up() {
        if !cfg!(windows) {
            return;
        }
        stub_cycle(false);
        stub_cycle(true);
    }

    fn stub_cycle(constrained: bool) {
        let tag = format!(
            "adtwrap-test-{}{}-{}",
            if constrained { "clm-" } else { "" },
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut p = Project::new(App::new("Contoso", "ÅÄÖ App", "1.0"));
        p.per_user.key = tag.clone();
        p.per_user.registry = vec![
            PerUserValue {
                key: format!(r"Software\{tag}\Deep\Er"),
                name: "It's $x".into(),
                value: Some("Dark ÅÄÖ".into()),
                ..Default::default()
            },
            PerUserValue {
                key: format!(r"Software\{tag}\Deep\Er"),
                name: "Count".into(),
                kind: RegistryType::DWord,
                value: Some(ParamValue::Int(4_000_000_000)),
                ..Default::default()
            },
            PerUserValue {
                key: format!(r"Software\{tag}\Deep"),
                kind: RegistryType::MultiString,
                value: Some(ParamValue::Array(vec!["a".into(), "b".into()])),
                ..Default::default()
            },
        ];
        p.per_user.files = vec![PerUserFile {
            source: r"sub\settings.json".into(),
            base: ProfileFolder::LocalAppData,
            destination: format!(r"{tag}\Conf"),
            overwrite: true,
        }];
        let dir = tempfile::tempdir().unwrap();
        let stub = dir.path().join(stub_name(&p));
        std::fs::write(&stub, render(&p, "t")).unwrap();
        std::fs::create_dir_all(dir.path().join(r"files\sub")).unwrap();
        std::fs::write(dir.path().join(r"files\sub\settings.json"), "{}").unwrap();

        let run = |mode: &str| {
            let mut c = std::process::Command::new("powershell.exe");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
            ]);
            if constrained {
                // A script no policy trusts runs in the session's language mode. The stub
                // logs it.
                c.arg("-Command").arg(format!(
                    "$ExecutionContext.SessionState.LanguageMode = 'ConstrainedLanguage'; & '{}' -Mode {mode}; exit $LASTEXITCODE",
                    stub.display()
                ));
            } else {
                c.arg("-File").arg(&stub).args(["-Mode", mode]);
            }
            c.status().unwrap()
        };
        let check = |script: &str| {
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let local = std::env::var("LOCALAPPDATA").unwrap();
        let receipt = std::path::Path::new(&local).join(format!(r"adtwrap\PerUser\{tag}.json"));
        let file = std::path::Path::new(&local).join(format!(r"{tag}\Conf\settings.json"));
        let reg = format!(r"HKCU:\Software\{tag}");

        assert!(run("Install").success());
        assert!(receipt.is_file() && file.is_file());
        // As code points: the console's code page would garble the letters.
        let points = |s: &str| {
            s.chars()
                .map(|c| (c as u32).to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        assert_eq!(
            check(&format!(
                r"[int[]][char[]](Get-ItemProperty -LiteralPath '{reg}\Deep\Er').'It''s $x' -join ','"
            )),
            points("Dark ÅÄÖ")
        );
        assert_eq!(
            check(&format!(
                r"(Get-Item -LiteralPath '{reg}\Deep\Er').GetValue('Count').ToString()"
            )),
            "-294967296"
        );
        assert_eq!(
            check(&format!(
                r"(Get-ItemProperty -LiteralPath '{reg}\Deep').'(default)' -join ','"
            )),
            "a,b"
        );
        // Again, as on a new version: nothing doubles in the receipt.
        assert!(run("Install").success());
        let text = std::fs::read_to_string(&receipt).unwrap();
        // Two values and the key it created.
        assert_eq!(text.matches("Deep\\\\Er\"").count(), 3, "{text}");

        assert!(run("Cleanup").success());
        let log = std::env::temp_dir().join(format!("adtwrap-PerUser-{tag}.log"));
        let log = std::fs::read_to_string(&log).unwrap();
        let wanted = if constrained {
            "ConstrainedLanguage"
        } else {
            "FullLanguage"
        };
        assert_eq!(log.matches(wanted).count(), 3, "{log}");
        assert!(!receipt.exists() && !file.exists());
        assert!(!std::path::Path::new(&local).join(&tag).exists());
        assert_eq!(check(&format!("Test-Path -LiteralPath '{reg}'")), "False");
        let _ = check(&format!(
            "Remove-Item -LiteralPath '{reg}' -Recurse -Force -ErrorAction SilentlyContinue"
        ));
    }
}
