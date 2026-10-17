#Requires -Version 5.1
<#
.SYNOPSIS
    Records what Windows changes on its own in an empty Windows Sandbox: the noise the
    footprint ignores.

.DESCRIPTION
    Starts a sandbox the way adtwrap does (wsb.exe, 8 GB, Smart App Control off, the same
    snapshot.ps1), installs nothing, and takes a snapshot every -IntervalSeconds for
    -Minutes. Each snapshot is compared with the first one; out\noise-<n>.tsv holds what
    changed. Run each file through `adtwrap footprint <file>` to see what the built-in
    ignore list (crates\adtwrap-runner\src\footprint-ignore.txt) does not cover yet, and add
    patterns for what is Windows's own.

    Windows changes more with network on and with someone signed in to the desktop, so
    measure with -Network and -Window as well. Run it again after a Windows update.

.EXAMPLE
    tools\Measure-SandboxNoise.ps1 -Network -Window
#>
[CmdletBinding()]
param(
    # Give the sandbox network access.
    [switch]$Network,
    # Open the sandbox window and wait for its desktop, as an interactive test does.
    [switch]$Window,
    [int]$Minutes = 12,
    [int]$IntervalSeconds = 120,
    [int]$MemoryMB = 8192,
    # A local folder outside AppData (Windows Sandbox cannot map folders from AppData).
    [string]$WorkRoot = (Join-Path $env:USERPROFILE '.adtwrap\sandbox')
)

$ErrorActionPreference = 'Stop'
$wsb = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wsb.exe'
if (-not (Test-Path $wsb)) { throw 'wsb.exe not found; it comes with Windows Sandbox on Windows 11 24H2' }

$mode = "$(if ($Network) { 'online' } else { 'offline' })-$(if ($Window) { 'window' } else { 'headless' })"
$work = Join-Path $WorkRoot "noise-$mode-$(Get-Date -Format yyyyMMdd-HHmmss)"
$run = Join-Path $work 'run'
$out = Join-Path $work 'out'
New-Item -ItemType Directory -Force $run, $out | Out-Null
Copy-Item (Join-Path $PSScriptRoot '..\crates\adtwrap-runner\src\snapshot.ps1') $run

$rounds = [math]::Max(1, [int][math]::Floor($Minutes * 60 / $IntervalSeconds))
@"
`$ErrorActionPreference = 'Continue'
`$out = 'C:\adtwrap\out'
# Started again while the sandbox boots; only the first one measures.
if (Test-Path (Join-Path `$out 'transcript.log')) { return }
Start-Transcript -Path (Join-Path `$out 'transcript.log') | Out-Null
# As run.ps1 does with Smart App Control turned off in the settings.
`$ci = 'HKLM:\SYSTEM\CurrentControlSet\Control\CI\Policy'
Set-ItemProperty -LiteralPath `$ci -Name VerifiedAndReputablePolicyState -Value 0 -Type DWord
& CiTool.exe --refresh --json | Out-Null
& C:\adtwrap\run\snapshot.ps1 capture start
for (`$i = 1; `$i -le $rounds; `$i++) {
    Start-Sleep -Seconds $IntervalSeconds
    & C:\adtwrap\run\snapshot.ps1 capture "s`$i"
    & C:\adtwrap\run\snapshot.ps1 diff start "s`$i" -Out (Join-Path `$out ('noise-{0:d2}.tsv' -f `$i))
}
Stop-Transcript | Out-Null
Set-Content -LiteralPath (Join-Path `$out 'done') -Value done
"@ | Set-Content -LiteralPath (Join-Path $run 'noise.ps1') -Encoding UTF8

function Folder([string]$HostPath, [string]$Inside, [bool]$ReadOnly) {
    "<MappedFolder><HostFolder>$([Security.SecurityElement]::Escape($HostPath))</HostFolder><SandboxFolder>$Inside</SandboxFolder><ReadOnly>$($ReadOnly.ToString().ToLower())</ReadOnly></MappedFolder>"
}
$config = "<Configuration><MemoryInMB>$MemoryMB</MemoryInMB><Networking>$(if ($Network) { 'Default' } else { 'Disable' })</Networking>" +
    '<ClipboardRedirection>Disable</ClipboardRedirection><PrinterRedirection>Disable</PrinterRedirection><MappedFolders>' +
    (Folder $run 'C:\adtwrap\run' $true) + (Folder $out 'C:\adtwrap\out' $false) +
    '</MappedFolders></Configuration>'

$started = & $wsb start --config $config --raw | ConvertFrom-Json
$id = $started.Id
if (-not $id) { throw "wsb start gave no id: $started" }
Write-Host "Sandbox $id ($mode), $rounds snapshot(s) every $IntervalSeconds s; results in $out"
try {
    if ($Window) {
        # `wsb connect` lasts as long as the window; it must not hold the measurement up.
        Start-Process -FilePath $wsb -ArgumentList @('connect', '--id', $id) -WindowStyle Hidden | Out-Null
        $deadline = (Get-Date).AddMinutes(3)
        do {
            Start-Sleep -Seconds 5
            & $wsb exec --id $id -c 'cmd.exe /c exit 0' -r ExistingLogin --raw 2>$null | Out-Null
        } until ($LASTEXITCODE -eq 0 -or (Get-Date) -gt $deadline)
    }
    # A sandbox that is still booting refuses the command; try until the transcript appears.
    $command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\adtwrap\run\noise.ps1'
    $deadline = (Get-Date).AddMinutes(3)
    while (-not (Test-Path (Join-Path $out 'transcript.log'))) {
        if ((Get-Date) -gt $deadline) { throw 'the measurement did not start within 3 minutes' }
        Start-Process -FilePath $wsb -ArgumentList @('exec', '--id', $id, '-c', "`"$command`"", '-r', 'System') -WindowStyle Hidden | Out-Null
        Start-Sleep -Seconds 15
    }
    $deadline = (Get-Date).AddMinutes($Minutes + 10)
    while (-not (Test-Path (Join-Path $out 'done'))) {
        if ((Get-Date) -gt $deadline) { throw 'the measurement did not finish in time' }
        Start-Sleep -Seconds 10
    }
} finally {
    & $wsb stop --id $id --raw | Out-Null
}
Get-ChildItem $out -Filter 'noise-*.tsv' | ForEach-Object {
    '{0}  {1} change(s)' -f $_.Name, (Get-Content $_.FullName | Measure-Object -Line).Lines
}
