# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 hoshimiyatenka
#
# This file is part of Tiangong Office. See LICENSE and
# LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.
#
# Manual Microsoft Word acceptance for a DOCX produced by tiangong-docx.
# The script opens the input read-only, records document metrics, saves a new
# copy in Word format and optionally verifies expected/forbidden text and
# minimum table, inline-shape, field and revision counts.
#
# It never edits or overwrites the input file. All paths are parameters, so the
# script can be copied to another Windows machine without changes.
#
# Example:
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\word-acceptance.ps1 `
#     -InputPath C:\office\edited.docx -OutputPath C:\office\word-resaved.docx `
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
    $application = New-Object -ComObject Word.Application
    $application.Visible = [bool]$Visible
    try { $application.DisplayAlerts = 0 } catch { }

    $version = [string]$application.Version
    # Record what actually served Word.Application: on machines where Word is
    # not installed, an alternative office suite can register that ProgID.
    $applicationName = ''
    $applicationPath = ''
    try { $applicationName = [string]$application.Name } catch { }
    try { $applicationPath = [string]$application.Path } catch { }
    $document = $application.Documents.Open($inputFull, $false, $true)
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
    catch [System.Runtime.InteropServices.COMException] {
        $document.SaveAs($outputFull, 16)
        $saved = $true
    }
    if (-not $saved) {
        throw "Word did not save the output file: $outputFull"
    }

    # Word keeps the saved document open after SaveAs2, so the output file stays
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
        application        = 'Microsoft Word'
        progId             = 'Word.Application'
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
