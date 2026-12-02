# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 hoshimiyatenka
#
# This file is part of Tiangong Office. See LICENSE and
# LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.
#
# Manual WPS Writer acceptance for a DOCX produced by tiangong-docx.
# The script opens the input read-only through the WPS COM automation object,
# records document metrics, saves a new copy and optionally verifies
# expected/forbidden text and minimum table, inline-shape, field and revision
# counts.
#
# It never edits or overwrites the input file. All paths are parameters, so the
# script can be copied to another Windows machine without changes.
#
# WPS Writer registers KWPS.Application on most installations. If this machine
# exposes a different ProgID, pass it explicitly with -ProgId and record the
# value in the acceptance evidence. Do not silently use Word's ProgID unless it
# is known to be served by WPS.
#
# Example:
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\wps-acceptance.ps1 `
#     -InputPath C:\office\edited.docx -OutputPath C:\office\wps-resaved.docx `
#     -ExpectedText "edited sentence" -ForbiddenText "original sentence" `
#     -MinimumTables 1 -MinimumInlineShapes 1 -MinimumFields 1 -MinimumRevisions 1

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$InputPath,

    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string]$OutputPath,

    [string]$ProgId = 'KWPS.Application',
    [string]$ExpectedText = '',
    [string]$ForbiddenText = '',
    [int]$MinimumTables = 0,
    [int]$MinimumInlineShapes = 0,
    [int]$MinimumFields = 0,
    [int]$MinimumRevisions = 0,
    [switch]$Visible,
    [switch]$Force
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-TextSha256([string]$Text) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Text)
        return ([System.BitConverter]::ToString($sha.ComputeHash($bytes))).Replace('-', '').ToLowerInvariant()
    }
    finally {
        $sha.Dispose()
    }
}

function Get-FileSha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$inputFull = [System.IO.Path]::GetFullPath($InputPath)
if (-not (Test-Path -LiteralPath $inputFull -PathType Leaf)) {
    throw "InputPath does not exist or is not a file: $inputFull"
}
if ([System.IO.Path]::GetExtension($inputFull) -ine '.docx') {
    throw "InputPath must be a .docx file: $inputFull"
}

$outputFull = [System.IO.Path]::GetFullPath($OutputPath)
if ($inputFull -ieq $outputFull) {
    throw "OutputPath must differ from InputPath: $outputFull"
}
$outputDirectory = [System.IO.Path]::GetDirectoryName($outputFull)
if (-not [string]::IsNullOrWhiteSpace($outputDirectory) -and -not (Test-Path -LiteralPath $outputDirectory -PathType Container)) {
    New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null
}
if (Test-Path -LiteralPath $outputFull) {
    if (-not $Force) {
        throw "Refusing to overwrite an existing output file: $outputFull (pass -Force to replace it)"
    }
    Remove-Item -LiteralPath $outputFull -Force
}

$application = $null
$document = $null
$exitCode = 0
$failures = New-Object System.Collections.Generic.List[string]

try {
    $application = New-Object -ComObject $ProgId
    try { $application.Visible = [bool]$Visible } catch { }
    try { $application.DisplayAlerts = 0 } catch { }

    $version = ''
    $applicationName = $ProgId
    $applicationPath = ''
    try { $version = [string]$application.Version } catch { }
    try { $applicationName = [string]$application.Name } catch { }
    # Record the executable location: KWPS.Application can be served by a
    # registered suite that is not the default WPS install, and the evidence
    # must name the application that actually did the reopen.
    try { $applicationPath = [string]$application.Path } catch { }

    $document = $application.Documents.Open($inputFull)
    $content = [string]$document.Content.Text

    $tables = -1
    $inlineShapes = -1
    $fields = -1
    $revisions = -1
    try { $tables = [int]$document.Tables.Count } catch { }
    try { $inlineShapes = [int]$document.InlineShapes.Count } catch { }
    try { $fields = [int]$document.Fields.Count } catch { }
    try { $revisions = [int]$document.Revisions.Count } catch { }

    $saved = $false
    try {
        $document.SaveAs2($outputFull, 16)
        $saved = $true
    }
    catch {
        $saved = $false
    }
    if (-not $saved) {
        $document.SaveAs($outputFull, 16)
        $saved = $true
    }
    if (-not $saved) {
        throw "WPS Writer did not save the output file: $outputFull"
    }

    # WPS keeps the saved document open after SaveAs2, so the output file stays
    # locked. Close and release the document before hashing the output.
    try { $document.Close(0) } catch { }
    try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($document) } catch { }
    $document = $null

    $outputHash = ''
    if (Test-Path -LiteralPath $outputFull -PathType Leaf) {
        $outputHash = Get-FileSha256 $outputFull
    }
    else {
        $failures.Add("Output file was not created: $outputFull")
    }

    if (-not [string]::IsNullOrEmpty($ExpectedText) -and -not $content.Contains($ExpectedText)) {
        $failures.Add("Expected text was not found: $ExpectedText")
    }
    if (-not [string]::IsNullOrEmpty($ForbiddenText) -and $content.Contains($ForbiddenText)) {
        $failures.Add("Forbidden text is still present: $ForbiddenText")
    }
    if ($MinimumTables -gt 0 -and $tables -lt $MinimumTables) {
        $failures.Add("Tables count $tables is below the required $MinimumTables")
    }
    if ($MinimumInlineShapes -gt 0 -and $inlineShapes -lt $MinimumInlineShapes) {
        $failures.Add("InlineShapes count $inlineShapes is below the required $MinimumInlineShapes")
    }
    if ($MinimumFields -gt 0 -and $fields -lt $MinimumFields) {
        $failures.Add("Fields count $fields is below the required $MinimumFields")
    }
    if ($MinimumRevisions -gt 0 -and $revisions -lt $MinimumRevisions) {
        $failures.Add("Revisions count $revisions is below the required $MinimumRevisions")
    }

    $result = [ordered]@{
        application        = "WPS Writer ($applicationName)"
        progId             = $ProgId
        applicationName    = $applicationName
        applicationPath    = $applicationPath
        applicationVersion = $version
        inputPath          = $inputFull
        inputSha256        = (Get-FileSha256 $inputFull)
        outputPath         = $outputFull
        outputSha256       = $outputHash
        textSha256         = (Get-TextSha256 $content)
        textLength         = $content.Length
        tables             = $tables
        inlineShapes       = $inlineShapes
        fields             = $fields
        revisions          = $revisions
        checksPassed       = ($failures.Count -eq 0)
    }
    $result | ConvertTo-Json -Depth 4

    foreach ($failure in $failures) {
        [Console]::Error.WriteLine("CHECK FAILED: $failure")
    }
    if ($failures.Count -gt 0) {
        $exitCode = 1
    }
}
catch {
    $exception = $_.Exception
    [Console]::Error.WriteLine("ERROR: " + $exception.GetType().FullName)
    [Console]::Error.WriteLine("MESSAGE: " + $exception.Message)
    if ($exception -is [System.Runtime.InteropServices.COMException]) {
        [Console]::Error.WriteLine(("HRESULT: 0x{0:X8}" -f $exception.HResult))
        if ($exception.HResult -eq -786427) {
            [Console]::Error.WriteLine('KNOWN: COMException 0xFFF40005 (document open failed)')
        }
    }
    $exitCode = 1
}
finally {
    if ($null -ne $document) {
        try { $document.Close(0) } catch { }
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($document) } catch { }
    }
    if ($null -ne $application) {
        try { $application.Quit() } catch { }
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($application) } catch { }
    }
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
}

exit $exitCode
