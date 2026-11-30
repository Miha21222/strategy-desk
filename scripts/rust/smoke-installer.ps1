<#
.SYNOPSIS
  Installer smoke for the Rust desk (stage 7): silent install into a temp folder,
  run the binary, install over itself, silent uninstall, check what is left.

.DESCRIPTION
  What it proves, in order:
    1. `setup /S /D=<dir with a space>` installs: exe, uninstall.exe, tvmcp\ (pyproject + uv.lock),
       no uv.exe, the HKCU "Apps" entry, the Start-menu shortcut.
    2. `strategy-desk.exe --help` exits 0 and prints the usage.
    3. `strategy-desk.exe run --window eu --date 2026-11-26` exits 1 and logs "no vault"
       into %APPDATA%\strategy-desk-rs\logs (no vault on this machine).
    4. The same installer over the installed copy (the updater's path, without /RELAUNCH:
       a window on a CI runner would never close).
    5. `uninstall.exe /S` removes the folder, the entry and the shortcut, and KEEPS the runtime
       (%APPDATA%\strategy-desk-rs\py, a marker file stands in for it).
    6. Install again, `uninstall.exe /S /REMOVERUNTIME`: the runtime goes too.
  Settings, chats and logs in %APPDATA%\strategy-desk-rs are kept by design; they are listed.

  It refuses to run on a PC that already has the Rust desk installed or its data folder:
  step 3 must never find a real vault (it would start a real review).

.EXAMPLE
  ./scripts/rust/smoke-installer.ps1 -Installer release/rust/strategy-desk-0.3.0-dev-x64-setup-DEMO.exe
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)] [string] $Installer,
    [string] $DirName = 'Strategy Desk RS'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$Installer = (Resolve-Path $Installer).Path
$tmp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$dir = Join-Path $tmp 'SD Smoke\app dir'
$data = Join-Path $env:APPDATA 'strategy-desk-rs'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\StrategyDeskRs'
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) "$DirName.lnk"
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) "$DirName.lnk"
$failures = New-Object System.Collections.Generic.List[string]

function Say([string] $m) { Write-Host "[smoke] $m" }
function Check([bool] $ok, [string] $what) {
    if ($ok) { Write-Host "  ok    $what" } else { Write-Host "  FAIL  $what" -ForegroundColor Red; $failures.Add($what) }
}
function Start-Wait([string] $exe, [string[]] $argv, [string] $stdout = '') {
    $p = @{ FilePath = $exe; ArgumentList = $argv; Wait = $true; PassThru = $true; NoNewWindow = $true }
    if ($stdout) { $p.RedirectStandardOutput = $stdout; $p.RedirectStandardError = "$stdout.err" }
    return (Start-Process @p).ExitCode
}
function Wait-Gone([string] $path, [int] $seconds = 60) {
    # The NSIS uninstaller copies itself to %TEMP% and returns at once.
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Test-Path -LiteralPath $path) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
    return -not (Test-Path -LiteralPath $path)
}

if (Test-Path -LiteralPath $key) { Write-Host '[smoke] the Rust desk is installed on this PC: refusing.'; exit 1 }
if (Test-Path -LiteralPath $data) { Write-Host "[smoke] $data exists (a desk ran here): refusing."; exit 1 }
if (Test-Path -LiteralPath (Split-Path -Parent $dir)) { Remove-Item -Recurse -Force -LiteralPath (Split-Path -Parent $dir) }

Say "installer: $Installer ($([math]::Round((Get-Item -LiteralPath $Installer).Length / 1MB, 1)) MB)"

Say '1. silent install'
$code = Start-Wait $Installer @('/S', "/D=$dir")
Check ($code -eq 0) "setup /S exit 0 (got $code)"
$exe = Join-Path $dir 'strategy-desk.exe'
Check (Test-Path -LiteralPath $exe) 'strategy-desk.exe'
Check (Test-Path -LiteralPath (Join-Path $dir 'uninstall.exe')) 'uninstall.exe'
Check (Test-Path -LiteralPath (Join-Path $dir 'tvmcp\pyproject.toml')) 'tvmcp\pyproject.toml'
Check (Test-Path -LiteralPath (Join-Path $dir 'tvmcp\uv.lock')) 'tvmcp\uv.lock'
Check (-not (Test-Path -LiteralPath (Join-Path $dir 'uv.exe'))) 'no uv.exe shipped (downloaded when provisioning)'
Check (Test-Path -LiteralPath $lnk) "Start-menu shortcut $lnk"
Check (-not (Test-Path -LiteralPath $desk)) 'no desktop shortcut (silent, never chosen)'
$entry = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
Check ($null -ne $entry -and $entry.InstallLocation -eq $dir) 'HKCU Uninstall entry, InstallLocation = the folder'
if ($entry) { Say "   DisplayName '$($entry.DisplayName)', DisplayVersion '$($entry.DisplayVersion)'" }

Say '2. --help'
$out = Join-Path $tmp 'sd-help.txt'
$code = Start-Wait $exe @('--help') $out
Check ($code -eq 0) "--help exit 0 (got $code)"
Check ((Get-Content -Raw -LiteralPath $out) -match 'usage: strategy-desk') '--help prints the usage'

Say '3. run --window eu (no vault: exit 1 + log)'
$code = Start-Wait $exe @('run', '--window', 'eu', '--date', '2026-11-26') (Join-Path $tmp 'sd-run.txt')
Check ($code -eq 1) "run exit 1 (got $code)"
$log = Join-Path $data 'logs\run-2026-11-26-eu.log'
Check (Test-Path -LiteralPath $log) "log $log"
if (Test-Path -LiteralPath $log) { Check ((Get-Content -Raw -LiteralPath $log) -match 'no vault') 'the log says why' }

Say '4. install over the installed copy, desktop shortcut asked for'
$code = Start-Wait $Installer @('/S', '/DESKTOP=1', "/D=$dir")
Check ($code -eq 0) "second setup /S /DESKTOP=1 exit 0 (got $code)"
Check (Test-Path -LiteralPath $exe) 'exe still there'
Check (Test-Path -LiteralPath $desk) "desktop shortcut $desk"

Say '4b. a silent update keeps the choice'
Remove-Item -LiteralPath $desk -ErrorAction SilentlyContinue
$code = Start-Wait $Installer @('/S', "/D=$dir")
Check ($code -eq 0) "third setup /S exit 0 (got $code)"
Check (Test-Path -LiteralPath $desk) 'desktop shortcut made again (remembered)'

Say '5. silent uninstall keeps the runtime'
$py = Join-Path $data 'py'
New-Item -ItemType Directory -Force -Path $py | Out-Null
Set-Content -LiteralPath (Join-Path $py 'marker.txt') -Value 'stands in for the venv'
$code = Start-Wait (Join-Path $dir 'uninstall.exe') @('/S')
Check ($code -eq 0) "uninstall /S exit 0 (got $code)"
Check (Wait-Gone $dir) 'install folder removed'
Check (-not (Test-Path -LiteralPath $key)) 'Uninstall entry removed'
Check (-not (Test-Path -LiteralPath $lnk)) 'shortcut removed'
Check (-not (Test-Path -LiteralPath $desk)) 'desktop shortcut removed'
Check (Test-Path -LiteralPath (Join-Path $py 'marker.txt')) 'runtime kept (silent = keep)'

Say '6. /REMOVERUNTIME removes it'
$code = Start-Wait $Installer @('/S', "/D=$dir")
Check ($code -eq 0) "setup /S exit 0 (got $code)"
$code = Start-Wait (Join-Path $dir 'uninstall.exe') @('/S', '/REMOVERUNTIME')
Check ($code -eq 0) "uninstall /S /REMOVERUNTIME exit 0 (got $code)"
Check (Wait-Gone $dir) 'install folder removed'
Check (Wait-Gone $py 10) 'runtime removed'

Say "left in $data (kept by design: settings, chats, logs):"
if (Test-Path -LiteralPath $data) {
    Get-ChildItem -LiteralPath $data -Recurse -Force | ForEach-Object { Write-Host "   $($_.FullName.Substring($data.Length))" }
}

if ($failures.Count) { Say "$($failures.Count) failed"; exit 1 }
Say 'all passed'
