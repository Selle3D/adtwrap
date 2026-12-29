#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the adtwrap release: the MSI (per machine) and the portable zip.

.DESCRIPTION
    1. Builds adtwrap.exe (the command line) from the core workspace.
    2. Fetches PowerShell Editor Services (Get-Pses.ps1), then builds the window and its
       MSI with Tauri; the MSI installs both executables and PSES.
    3. Packs the same two executables and PSES with README, LICENSE and
       THIRD-PARTY-NOTICES.txt into a portable zip.
       PSES sits next to adtwrap-gui.exe as in the MSI, where the window looks for it; the
       source-tree copy is only used by debug builds.

    Needs trunk, tauri-cli and wasm-bindgen-cli (see README). The MSI step downloads the WiX
    toolset the first time, as Tauri does; everything else builds offline.

    The compiler writes the source paths into the programs (they name the file in a panic
    message). They are shortened here, so a release does not say whose computer built it, and
    the script stops if one is left.

.PARAMETER OutputPath
    Where the MSI and the zip end up. Defaults to .\release.
#>
[CmdletBinding()]
param(
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'
if (-not $OutputPath) { $OutputPath = Join-Path $PSScriptRoot '..\release' }
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$gui = Join-Path $root 'apps\adtwrap-gui'
$tauri = Join-Path $gui 'src-tauri'

function Invoke-Step([string]$What, [scriptblock]$Do) {
    Write-Host "== $What"
    & $Do
    if ($LASTEXITCODE -ne 0) { throw "$What failed ($LASTEXITCODE)" }
}

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

Write-Host '== PowerShell Editor Services'
& (Join-Path $PSScriptRoot 'Get-Pses.ps1')

New-Item -ItemType Directory -Force (Join-Path $tauri 'bin') | Out-Null
$notices = Join-Path $tauri 'bin\THIRD-PARTY-NOTICES.txt'
Write-Host '== third-party notices'
& (Join-Path $PSScriptRoot 'Write-ThirdPartyNotices.ps1') -OutputPath $notices

# Cargo adds these to the flags in .cargo\config.toml; RUSTFLAGS would replace them, and the
# static C runtime with them. Cargo splits the value at spaces.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
if ("$cargoHome$root" -match '\s') { throw "The paths '$cargoHome' and '$root' must not contain spaces." }
$remap = "--remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$root=adtwrap"
$flagNames = 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS', 'CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS'
$flagsBefore = @{}
foreach ($name in $flagNames) {
    $flagsBefore[$name] = [Environment]::GetEnvironmentVariable($name)
    [Environment]::SetEnvironmentVariable($name, "$($flagsBefore[$name]) $remap".Trim())
}

try {
    # From the repository, so cargo reads .cargo\config.toml (static C runtime).
    Push-Location $root
    try {
        Invoke-Step 'command line' { cargo build --release --locked -p adtwrap-cli }
    }
    finally {
        Pop-Location
    }
    $cli = Join-Path $root 'target\release\adtwrap.exe'
    Copy-Item $cli (Join-Path $tauri 'bin\adtwrap.exe') -Force

    # Trunk reads NO_COLOR as true/false and rejects the common NO_COLOR=1.
    if ($env:NO_COLOR) { $env:NO_COLOR = 'true' }
    Push-Location $tauri
    try {
        Invoke-Step 'window and MSI' { cargo tauri build --config tauri.release.conf.json -- --locked }
    }
    finally {
        Pop-Location
    }
}
finally {
    foreach ($name in $flagNames) { [Environment]::SetEnvironmentVariable($name, $flagsBefore[$name]) }
}

# The front end is compressed inside the window's executable, so its own file is read.
$window = Join-Path $gui 'target\release\adtwrap-gui.exe'
$latin1 = [System.Text.Encoding]::GetEncoding(28591)
foreach ($file in @($cli, $window) + @(Get-ChildItem (Join-Path $gui 'ui\dist\*.wasm')).FullName) {
    $text = $latin1.GetString([System.IO.File]::ReadAllBytes($file))
    foreach ($path in $cargoHome, $env:USERPROFILE, $root.Path) {
        foreach ($form in $path, ($path -replace '\\', '/')) {
            if ($text.IndexOf($form, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
                throw "$file contains the path $form"
            }
        }
    }
}
foreach ($file in $cli, $window) {
    $info = (Get-Item $file).VersionInfo
    if ($info.ProductName -ne 'adtwrap' -or $info.ProductVersion -ne $version) {
        throw "$file says it is '$($info.ProductName)' '$($info.ProductVersion)', not adtwrap $version"
    }
}

New-Item -ItemType Directory -Force $OutputPath | Out-Null
$OutputPath = Resolve-Path $OutputPath
$msi = Get-ChildItem (Join-Path $gui 'target\release\bundle\msi\*.msi') | Sort-Object LastWriteTime | Select-Object -Last 1
Copy-Item $msi.FullName $OutputPath -Force

$stage = Join-Path ([System.IO.Path]::GetTempPath()) "adtwrap-portable-$PID"
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $window, $cli, $notices $stage
Copy-Item (Join-Path $tauri 'pses') (Join-Path $stage 'pses') -Recurse
Copy-Item (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE') $stage
Set-Content -Path (Join-Path $stage 'PORTABLE.txt') -Encoding UTF8 -Value @(
    "adtwrap $version, portable.",
    '',
    'adtwrap-gui.exe is the window, adtwrap.exe the command line, pses\ the PowerShell',
    'Editor Services the editor uses (keep it next to adtwrap-gui.exe). Settings are kept in',
    '%APPDATA%\adtwrap and the PSADT cache in %LOCALAPPDATA%\adtwrap-cache, as with the MSI.',
    'The window needs the Microsoft Edge WebView2 runtime, which Windows 11 includes.'
)
$zip = Join-Path $OutputPath "adtwrap_${version}_x64_portable.zip"
Remove-Item $zip -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item $stage -Recurse -Force

# This version's MSI and zip only: not SHA256SUMS.txt itself, not earlier releases. The sums
# are worked out before the file is written, which would otherwise be read while open. Lines
# end with LF: sha256sum -c takes a CR as part of the file name.
$sums = @(Get-Item -Path (Join-Path $OutputPath "adtwrap_${version}_*") | ForEach-Object {
        $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        '{0}  {1}' -f $hash, $_.Name
    })
Set-Content -Path (Join-Path $OutputPath 'SHA256SUMS.txt') -Encoding ASCII -NoNewline -Value (($sums -join "`n") + "`n")
Get-Content (Join-Path $OutputPath 'SHA256SUMS.txt')
