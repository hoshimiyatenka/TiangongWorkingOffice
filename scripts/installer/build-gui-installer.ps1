# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 hoshimiyatenka
#
# This file is part of Tiangong Office. See LICENSE and
# LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.
<#
.SYNOPSIS
  Builds the Tiangong Office Windows installer from a prepared payload directory.

.DESCRIPTION
  Copies nothing and builds nothing: it checks that the payload contains the
  executable, reads the workspace version, finds the Inno Setup compiler and
  invokes it with the defines tiangong-office.iss expects.

  Run it after `cargo build --release` of the desktop crate, or point -PayloadDir
  at a distribution directory that already holds the executable and its DLLs.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\build-gui-installer.ps1

.EXAMPLE
  .\build-gui-installer.ps1 -PayloadDir ..\..\target\release -Version 0.1.0
#>
[CmdletBinding()]
param(
    [string]$PayloadDir = (Join-Path $PSScriptRoot '..\..\target\release'),
    [string]$AppExe = 'tiangong-office.exe',
    [string]$Version = '',
    [string]$Iscc = ''
)

$ErrorActionPreference = 'Stop'

function Resolve-FullPath([string]$Path) {
    $resolved = Resolve-Path -LiteralPath $Path -ErrorAction SilentlyContinue
    if (-not $resolved) {
        throw "path does not exist: $Path"
    }
    return $resolved.ProviderPath
}

if (-not $Version) {
    $manifest = Join-Path $PSScriptRoot '..\..\Cargo.toml'
    $text = Get-Content -LiteralPath $manifest -Raw
    $match = [regex]::Match($text, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
    if (-not $match.Success) {
        throw "cannot read [workspace.package] version from $manifest"
    }
    $Version = $match.Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+') {
    throw "version must start with three numbers, got: $Version"
}
$quad = "$Version.0"

$payload = Resolve-FullPath $PayloadDir
$exe = Join-Path $payload $AppExe
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw "payload has no $AppExe. Build the desktop binary first (cargo build --release) or pass -PayloadDir pointing at a prepared distribution directory."
}

if (-not $Iscc) {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )
    $Iscc = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $Iscc) {
        throw "Inno Setup 6 (ISCC.exe) not found. Install it from https://jrsoftware.org/isinfo.php or pass -Iscc."
    }
}

$script = Join-Path $PSScriptRoot 'tiangong-office.iss'
Write-Host "compiler : $Iscc"
Write-Host "version  : $Version ($quad)"
Write-Host "payload  : $payload"
Write-Host "script   : $script"

& $Iscc "/DAppVersion=$Version" "/DVersionQuad=$quad" "/DSourceDir=$payload" "/DAppExe=$AppExe" $script
if ($LASTEXITCODE -ne 0) {
    throw "ISCC failed with exit code $LASTEXITCODE"
}

$output = Join-Path $PSScriptRoot "dist\tiangong-office-$Version-setup.exe"
if (-not (Test-Path -LiteralPath $output -PathType Leaf)) {
    throw "ISCC reported success but $output is missing"
}
$size = (Get-Item -LiteralPath $output).Length
Write-Host "installer: $output ($size bytes)"
