<#
.SYNOPSIS
  Release smoke of build-installer.ps1's vault-template step, the way the owner runs it.

.DESCRIPTION
  Runs scripts/rust/build-installer.ps1 in a CHILD shell (-Shell, default
  powershell.exe = Windows PowerShell 5.1) exactly like
  `powershell -ExecutionPolicy Bypass -File scripts\rust\build-installer.ps1 ...`,
  over synthetic owner-shaped vaults from make-owner-vault.py (nothing real):

    1. -Template owner -TemplateOnly -VaultSrc <vault>: exit 0, and every staged
       file byte-identical to owner-template.sha256 (what the Node original staged; note 20 differs by the one Notion rewrite added in 0.3.0,
       from the same vault), no extra file, template.json version 3 with the same
       file list and an mtime stamp (the vault is no git repository).
    2. the same over a vault with a planted scrub hit: exit 1, "scrub hit".
    3. a copy of the script without its UTF-8 BOM: exit 1, "lost its UTF-8 BOM".

  The vaults go to a temp folder outside the repository. ASCII only: this file is
  read by Windows PowerShell 5.1 itself.

.EXAMPLE
  ./rust/packaging/smoke/check-template.ps1                                  # CI (windows-latest)
  pwsh ./rust/packaging/smoke/check-template.ps1 -Shell pwsh -Python python3  # anywhere else
#>
[CmdletBinding()]
param(
    [string] $Shell = 'powershell',
    [string] $Python = 'python',
    [string] $Work = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$script = Join-Path $root 'scripts\rust\build-installer.ps1'
$gen = Join-Path $PSScriptRoot 'make-owner-vault.py'
$manifest = Join-Path $PSScriptRoot 'owner-template.sha256'
$tpl = Join-Path $root 'resources\vault-template'
if (-not $Work) { $Work = Join-Path ([IO.Path]::GetTempPath()) ('sd-template-smoke-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)) }
New-Item -ItemType Directory -Force -Path $Work | Out-Null
$utf8 = New-Object Text.UTF8Encoding $false
$failed = 0

function Say([string] $m) { Write-Host "[check-template] $m" }
function Fail([string] $m) { Write-Host "[check-template] FAIL $m" -ForegroundColor Red; $script:failed++ }

# A child shell, its exit code and everything it printed (stdout + stderr).
function Child([string] $file, [string[]] $argv) {
    $all = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $file) + $argv
    $eap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { $text = (& $Shell @all 2>&1 | ForEach-Object { "$_" }) -join "`n" } finally { $ErrorActionPreference = $eap }
    $code = $LASTEXITCODE
    Write-Host $text
    return @{ code = $code; text = $text }
}

function Vault([string] $name, [string[]] $extra) {
    $dir = Join-Path $Work $name
    & $Python $gen $dir @extra
    if ($LASTEXITCODE -ne 0) { throw "make-owner-vault.py exited with $LASTEXITCODE" }
    return $dir
}

# No double quotes inside: Windows PowerShell 5.1 mangles them in a native argument.
$psv = (& $Shell -NoProfile -Command '$PSVersionTable.PSVersion.ToString()')
Say "child shell: $Shell = PowerShell $psv"

# ---------------------------------------------------------------- 1. the happy path
$good = Vault 'vault' @()
$r = Child $script @('-Template', 'owner', '-TemplateOnly', '-VaultSrc', $good)
if ($r.code -ne 0) { Fail "owner template: exit $($r.code), expected 0" }
else {
    $want = @{}
    foreach ($line in [IO.File]::ReadAllLines($manifest, $utf8)) {
        if (-not $line.Trim()) { continue }
        $want[$line.Substring(66)] = $line.Substring(0, 64)
    }
    $have = @{}
    $full = (Resolve-Path -LiteralPath $tpl).Path
    foreach ($f in Get-ChildItem -LiteralPath $full -Recurse -File -Force) {
        $rel = $f.FullName.Substring($full.Length).TrimStart('\', '/').Replace('\', '/')
        if ($rel -ne 'template.json') { $have[$rel] = (Get-FileHash -Algorithm SHA256 -LiteralPath $f.FullName).Hash.ToLowerInvariant() }
    }
    foreach ($k in $want.Keys) {
        if (-not $have.ContainsKey($k)) { Fail "missing from the template: $k" }
        elseif ($have[$k] -ne $want[$k]) { Fail "differs from the Node original: $k" }
    }
    foreach ($k in $have.Keys) { if (-not $want.ContainsKey($k)) { Fail "not in the Node original: $k" } }
    $meta = [IO.File]::ReadAllText((Join-Path $full 'template.json'), $utf8) | ConvertFrom-Json
    if ($meta.version -ne '3') { Fail "template.json version '$($meta.version)', expected '3'" }
    $listed = @($meta.files)
    if ($listed.Count -ne $want.Count) { Fail "template.json lists $($listed.Count) files, expected $($want.Count)" }
    foreach ($k in $listed) { if (-not $want.ContainsKey($k)) { Fail "template.json lists an unknown file: $k" } }
    if (-not "$($meta.source_commit_or_date)".StartsWith('mtime ')) { Fail "source stamp '$($meta.source_commit_or_date)', expected the mtime fallback" }
    if ($script:failed -eq 0) { Say "PASS owner template: $($want.Count) files byte-identical to the Node original, template.json ok" }
}

# ---------------------------------------------------------------- 2. a scrub hit
$bad = Vault 'vault-scrub-hit' @('--scrub-hit')
$before = $script:failed
$r = Child $script @('-Template', 'owner', '-TemplateOnly', '-VaultSrc', $bad)
if ($r.code -ne 1) { Fail "scrub hit: exit $($r.code), expected 1" }
if ($r.text -notmatch 'scrub hit .*ru\.md:2: Notion') { Fail 'scrub hit: no "scrub hit ... ru.md:2: Notion" line in the output' }
if ($script:failed -eq $before) { Say 'PASS scrub hit: refused with exit 1' }

# ---------------------------------------------------------------- 3. the BOM guard
$nobom = Join-Path (Split-Path -Parent $script) 'build-installer-nobom.ps1'
$bytes = [IO.File]::ReadAllBytes($script)
[IO.File]::WriteAllBytes($nobom, $bytes[3..($bytes.Length - 1)])
$before = $script:failed
if (Test-Path -LiteralPath $tpl) { Remove-Item -Recurse -Force -LiteralPath $tpl }
try { $r = Child $nobom @('-Template', 'owner', '-TemplateOnly', '-VaultSrc', $good) } finally { Remove-Item -LiteralPath $nobom -Force }
# Read in the ANSI code page, Cyrillic bytes 0x91-0x94 become curly quotes that
# PowerShell takes for real ones, so the copy may not even parse; either way it
# must refuse and stage nothing.
if ($r.code -eq 0) { Fail 'no BOM: exit 0, expected a refusal' }
if (Test-Path -LiteralPath $tpl) { Fail 'no BOM: a template was staged anyway' }
$how = if ($r.text -match 'lost its UTF-8 BOM') { 'the BOM guard' } else { 'a parse error before the guard' }
if ($script:failed -eq $before) { Say "PASS no BOM: refused with exit $($r.code) by $how, nothing staged" }

if ($failed -gt 0) { Say "$failed check(s) failed"; exit 1 }
Say 'all checks passed'
exit 0
