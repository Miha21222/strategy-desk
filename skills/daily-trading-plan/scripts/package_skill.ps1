# Packs the working copy of the skill into daily-trading-plan.skill (a zip) for upload to the Claude account.
# Usage:  powershell -ExecutionPolicy Bypass -File package_skill.ps1 [-OutDir <folder>]
# The package holds SKILL.md, LESSONS.md (a snapshot), scripts\ and templates\ inside a top folder
# "daily-trading-plan". Backups (*.bak*), __pycache__ and this session's leftovers are left out.
# ASCII only on purpose: Windows PowerShell 5.1 reads BOM-less files as ANSI.
param([string]$OutDir = "")
$ErrorActionPreference = "Stop"
$src = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)   # ...\daily-trading-plan
if (-not (Test-Path (Join-Path $src "SKILL.md"))) { throw "SKILL.md not found in $src" }
if (-not $OutDir) { $OutDir = Split-Path -Parent $src }
New-Item -ItemType Directory -Force $OutDir | Out-Null

$stage = Join-Path $env:TEMP ("dtp-skill-" + [guid]::NewGuid().ToString("N"))
$root  = Join-Path $stage "daily-trading-plan"
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item (Join-Path $src "SKILL.md")   $root
if (Test-Path (Join-Path $src "LESSONS.md")) { Copy-Item (Join-Path $src "LESSONS.md") $root }
foreach ($sub in "scripts", "templates") {
    $from = Join-Path $src $sub
    if (-not (Test-Path $from)) { continue }
    $to = Join-Path $root $sub
    New-Item -ItemType Directory -Force $to | Out-Null
    Get-ChildItem $from -File | Where-Object { $_.Name -notlike "*.bak*" -and $_.Extension -ne ".pyc" } | ForEach-Object { Copy-Item $_.FullName $to }
}

$out = Join-Path $OutDir "daily-trading-plan.skill"
if (Test-Path $out) { Remove-Item $out -Confirm:$false }
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
# Entries are added one by one with forward slashes: CreateFromDirectory on Windows PowerShell 5.1
# writes backslashes, and a non-Windows unpacker then sees no folders at all.
$zipW = [System.IO.Compression.ZipFile]::Open($out, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    Get-ChildItem $stage -Recurse -File | Sort-Object FullName | ForEach-Object {
        $rel = $_.FullName.Substring($stage.Length + 1).Replace("\", "/")
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zipW, $_.FullName, $rel, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null
    }
} finally { $zipW.Dispose() }
Remove-Item $stage -Recurse -Force -Confirm:$false

$zip = [System.IO.Compression.ZipFile]::OpenRead($out)
$n = $zip.Entries.Count
$zip.Dispose()
Write-Output ("Packed {0} files into {1} ({2:N0} bytes)" -f $n, $out, (Get-Item $out).Length)
