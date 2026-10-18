#Requires -Version 5.1
<#
.SYNOPSIS
    Fetches PowerShell Editor Services for the window's full PowerShell IntelliSense.

.DESCRIPTION
    Downloads the pinned PowerShellEditorServices release from GitHub, checks it against the
    SHA-256 below, and unpacks it to apps\adtwrap-gui\src-tauri\pses (not in git).
    tools\Build-Release.ps1 bundles that folder with the window. Without it the editor
    still completes PSADT commands from the catalog. Run this before building the window:
    its build.rs records the SHA-256 of every file here, and the window starts PSES only
    from a folder that matches.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$version = '4.7.0'
$sha256 = '5084f0326cc88539e9d880b08f6c52ce5be4672bb8ecee8921e35f8895a6b9d7'
$url = "https://github.com/PowerShell/PowerShellEditorServices/releases/download/v$version/PowerShellEditorServices.zip"

$dest = Join-Path $PSScriptRoot '..\apps\adtwrap-gui\src-tauri\pses'
$marker = Join-Path $dest 'VERSION'
if ((Test-Path $marker) -and ((Get-Content $marker -Raw).Trim() -eq "$version $sha256")) {
    Write-Host "PowerShell Editor Services $version is already in place."
    return
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) "adtwrap-pses-$PID"
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    $zip = Join-Path $tmp 'PowerShellEditorServices.zip'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
    $actual = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $sha256) { throw "SHA-256 mismatch: expected $sha256, got $actual" }
    if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
    Expand-Archive -Path $zip -DestinationPath $dest
    Set-Content -Path $marker -Value "$version $sha256" -Encoding ASCII
    Write-Host "PowerShell Editor Services $version unpacked to $dest"
}
finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
