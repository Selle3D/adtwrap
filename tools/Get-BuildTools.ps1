#Requires -Version 5.1
<#
.SYNOPSIS
    Fetches the finished build tools a release needs: trunk, tauri-cli and wasm-bindgen-cli.

.DESCRIPTION
    Each file comes from the project's own release on GitHub and must have the SHA-256 written
    here; anything else stops the script before it is unpacked. The release build uses this
    instead of compiling the tools, which takes half an hour.

    To move to a new version, change the address and the checksum together. wasm-bindgen must
    match the crate in apps\adtwrap-gui\Cargo.lock.

.PARAMETER OutputPath
    The folder the programs end up in. Put it on PATH before Build-Release.ps1.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$tools = @(
    @{
        Uri    = 'https://github.com/trunk-rs/trunk/releases/download/v0.21.14/trunk-x86_64-pc-windows-msvc.zip'
        Sha256 = 'cd6ac15b9daff0365e5695036791ef2ce3c63f61c014f5a8c532363266e4569c'
        Exe    = 'trunk.exe'
    }
    @{
        Uri    = 'https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v2.12.3/cargo-tauri-x86_64-pc-windows-msvc.zip'
        Sha256 = '563cb2aef280c393688cebaff1a9fd4a2f6df4fdb9be2c665ff3c798a4ffe7c2'
        Exe    = 'cargo-tauri.exe'
    }
    @{
        Uri    = 'https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.129/wasm-bindgen-0.2.129-x86_64-pc-windows-msvc.tar.gz'
        Sha256 = '79e348c169d0c10c0b287647f1e753d0985353ca96800bc29be8f4261baf13e6'
        Exe    = 'wasm-bindgen.exe'
    }
)

New-Item -ItemType Directory -Force $OutputPath | Out-Null
$work = Join-Path ([IO.Path]::GetTempPath()) "adtwrap-tools-$([guid]::NewGuid())"
New-Item -ItemType Directory $work | Out-Null
try {
    foreach ($tool in $tools) {
        $name = ([uri]$tool.Uri).Segments[-1]
        $file = Join-Path $work $name
        Invoke-WebRequest -Uri $tool.Uri -OutFile $file -UseBasicParsing
        $hash = (Get-FileHash -Algorithm SHA256 $file).Hash
        if ($hash -ne $tool.Sha256) { throw "$name has SHA-256 $hash, expected $($tool.Sha256)" }

        # Windows' own tar reads both zip and tar.gz; another one on PATH may not.
        $unpacked = Join-Path $work ($tool.Exe + '.d')
        New-Item -ItemType Directory $unpacked | Out-Null
        & (Join-Path $env:SystemRoot 'System32\tar.exe') -xf $file -C $unpacked
        if ($LASTEXITCODE -ne 0) { throw "$name could not be unpacked ($LASTEXITCODE)" }
        $exe = @(Get-ChildItem $unpacked -Recurse -File -Filter $tool.Exe)
        if ($exe.Count -ne 1) { throw "$name holds $($exe.Count) $($tool.Exe), expected one" }
        Copy-Item $exe[0].FullName $OutputPath -Force
        Write-Host "$($tool.Exe) from $name"
    }
}
finally {
    Remove-Item -Recurse -Force $work
}
