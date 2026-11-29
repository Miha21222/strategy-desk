<#
.SYNOPSIS
  Builds the Rust desk's Windows installer: strategy-desk-<version>-x64-setup.exe + .sha256.

.DESCRIPTION
  Stage 7 (docs/rust/TZ.md). Every outside input is pinned in rust/packaging/pins.toml.

    1. uv      - the pinned wheel from PyPI, sha256-checked, unpacked into build/rust/uv/<ver>
                 (used here for `uv lock --check` only; the installer ships no uv).
    2. tvmcp   - the pinned commit of tvmcp_repo (a fresh shallow fetch, or -TvmcpSrc
                 if that checkout is clean and AT the pin), `uv lock --check` (a drifted
                 lock = a first run that cannot succeed on the trader's PC), then staged
                 into build/rust/tvmcp-payload (pyproject, uv.lock, README, LICENSE, src, scripts).
    3. template - `-Template owner`: node scripts/stage-vault.mjs (the owner's vault, scrubbed,
                 into resources/vault-template; gitignored, NEVER committed). `-Template demo`:
                 a synthetic template (CI smoke only; the installer is named ...-setup-DEMO.exe,
                 a name the updater never picks).
    4. exe     - cargo build --release -p desk-ui --features desk-app/vault-template,
                 with DESK_VERSION=<version> (what the updater compares).
    5. NSIS    - makensis rust/packaging/installer.nsi, then the .sha256 (sha256sum format).

  Size gates (docs/rust/TEAM.md): exe <= 15 MB, installer <= 20 MB; -AllowOversize to pass anyway.
  Release builds happen on the owner's PC with -Template owner. Nothing here uploads anything.

.EXAMPLE
  ./scripts/rust/build-installer.ps1                         # the release: 0.3.0 from rust/Cargo.toml
  ./scripts/rust/build-installer.ps1 -Template demo          # what CI does
#>
[CmdletBinding()]
param(
    [ValidateSet('owner', 'demo')] [string] $Template = 'owner',
    # Default: the workspace version of rust/Cargo.toml (0.3.0).
    [string] $Version = '',
    # stage-vault.mjs --src (else its own default / SD_VAULT_SRC).
    [string] $VaultSrc = '',
    # A tvmcp checkout to use instead of a fresh fetch; must be clean and at the pin.
    [string] $TvmcpSrc = '',
    [string] $Out = 'release/rust',
    # The install folder, Start-menu shortcut and "Apps" name. Stays
    # 'Strategy Desk RS' in 0.3.0: the Electron desk (0.2.x) lives in
    # %LOCALAPPDATA%\Programs\Strategy Desk and stays installed during the
    # 0.3.0 switchover; a shared folder would let its
    # uninstaller delete this app. Updates install over the folder recorded in
    # HKCU (InstallDirRegKey), so a later rename needs a migration, not this flag.
    [string] $DirName = 'Strategy Desk RS',
    [switch] $AllowOversize
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$rust = Join-Path $root 'rust'
$work = Join-Path $root 'build\rust'
New-Item -ItemType Directory -Force -Path $work | Out-Null

function Die([string] $msg) { Write-Host "[build-installer] $msg" -ForegroundColor Red; exit 1 }
function Say([string] $msg) { Write-Host "[build-installer] $msg" }
function Run([string] $exe, [string[]] $argv) {
    & $exe @argv
    if ($LASTEXITCODE -ne 0) { Die "$exe $($argv -join ' ') exited with $LASTEXITCODE" }
}
function Sha256([string] $path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant() }

# ---------------------------------------------------------------- pins
$pinsText = Get-Content -Raw -LiteralPath (Join-Path $rust 'packaging\pins.toml')
function Pin([string] $key) {
    $m = [regex]::Match($pinsText, '(?m)^\s*' + [regex]::Escape($key) + '\s*=\s*"([^"]*)"\s*$')
    if (-not $m.Success) { Die "rust/packaging/pins.toml has no $key" }
    return $m.Groups[1].Value
}

# ---------------------------------------------------------------- version
if (-not $Version) {
    $cargo = Get-Content -Raw -LiteralPath (Join-Path $rust 'Cargo.toml')
    $Version = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Groups[1].Value
}
$semver = '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'
$vm = [regex]::Match($Version, $semver)
if (-not $vm.Success) { Die "not a version: '$Version' (expected e.g. 0.3.0 or 0.3.0-rc.1)" }
$viVersion = '{0}.{1}.{2}.0' -f $vm.Groups[1].Value, $vm.Groups[2].Value, $vm.Groups[3].Value
if ($Template -eq 'owner' -and $Version.Contains('-')) {
    Say "note: '$Version' is a pre-release; the updater never offers pre-releases."
}
Say "version $Version, template $Template, folder '$DirName'"

# ---------------------------------------------------------------- 1. uv
$uvVersion = Pin 'uv_version'
$uvDir = Join-Path $work "uv\$uvVersion"
$uv = Join-Path $uvDir 'uv.exe'
if (-not (Test-Path -LiteralPath $uv) -or (Sha256 $uv) -ne (Pin 'uv_exe_sha256')) {
    New-Item -ItemType Directory -Force -Path $uvDir | Out-Null
    $wheel = Join-Path $uvDir "uv-$uvVersion.zip"
    Say "download uv $uvVersion <- $(Pin 'uv_url')"
    $ProgressPreference = 'SilentlyContinue'
    # Windows PowerShell 5.1 still offers TLS 1.0 first; PyPI wants 1.2+.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing -Uri (Pin 'uv_url') -OutFile $wheel
    if ((Sha256 $wheel) -ne (Pin 'uv_sha256')) { Remove-Item -LiteralPath $wheel; Die 'the uv wheel does not match uv_sha256' }
    $unz = Join-Path $uvDir 'unz'
    Expand-Archive -LiteralPath $wheel -DestinationPath $unz -Force
    Copy-Item -LiteralPath (Join-Path $unz ((Pin 'uv_member') -replace '/', '\')) -Destination $uv -Force
    Remove-Item -Recurse -Force -LiteralPath $unz, $wheel
    if ((Sha256 $uv) -ne (Pin 'uv_exe_sha256')) { Remove-Item -LiteralPath $uv; Die 'uv.exe does not match uv_exe_sha256' }
}
Say "uv: $(& $uv --version)"

# ---------------------------------------------------------------- 2. tvmcp
$commit = Pin 'tvmcp_commit'
if ($TvmcpSrc) {
    $src = (Resolve-Path $TvmcpSrc).Path
    $head = (& git -C $src rev-parse HEAD).Trim()
    if ($head -ne $commit) { Die "$src is at $head, the pin is $commit (rust/packaging/pins.toml)" }
    if (& git -C $src status --porcelain --untracked-files=no) { Die "$src has uncommitted changes" }
} else {
    $src = Join-Path $work 'tvmcp-src'
    if (Test-Path -LiteralPath $src) { Remove-Item -Recurse -Force -LiteralPath $src }
    New-Item -ItemType Directory -Force -Path $src | Out-Null
    Run git @('-C', $src, 'init', '-q')
    Run git @('-C', $src, 'fetch', '-q', '--depth', '1', (Pin 'tvmcp_repo'), $commit)
    Run git @('-C', $src, '-c', 'advice.detachedHead=false', 'checkout', '-q', 'FETCH_HEAD')
}
Say "tvmcp @ $commit"
Run $uv @('lock', '--check', '--project', $src)
Say 'uv lock --check: uv.lock matches pyproject.toml'

$payload = Join-Path $work 'tvmcp-payload'
if (Test-Path -LiteralPath $payload) { Remove-Item -Recurse -Force -LiteralPath $payload }
New-Item -ItemType Directory -Force -Path $payload | Out-Null
foreach ($item in @('pyproject.toml', 'uv.lock', 'README.md', 'LICENSE', 'src', 'scripts')) {
    $from = Join-Path $src $item
    if (-not (Test-Path -LiteralPath $from)) {
        if ($item -eq 'LICENSE') { continue }
        Die "$item is missing from the tvmcp checkout"
    }
    Copy-Item -Recurse -Force -LiteralPath $from -Destination $payload
}
Get-ChildItem -LiteralPath $payload -Recurse -Directory -Force |
    Where-Object { $_.Name -in @('__pycache__', '.pytest_cache', '.mypy_cache') } |
    Remove-Item -Recurse -Force
$staged = [ordered]@{ repo = (Pin 'tvmcp_repo'); commit = $commit; uv = $uvVersion }
[IO.File]::WriteAllText((Join-Path $payload 'STAGED.json'), ($staged | ConvertTo-Json), (New-Object Text.UTF8Encoding $false))

# ---------------------------------------------------------------- 3. template
$tpl = Join-Path $root 'resources\vault-template'
if ($Template -eq 'owner') {
    $node = @('scripts/stage-vault.mjs')
    if ($VaultSrc) { $node += @('--src', $VaultSrc) }
    Push-Location $root
    try { Run node $node } finally { Pop-Location }
    if (Test-Path -LiteralPath (Join-Path $tpl '.demo-template')) { Die 'resources/vault-template is the demo one' }
} else {
    if (Test-Path -LiteralPath $tpl) { Remove-Item -Recurse -Force -LiteralPath $tpl }
    $files = [ordered]@{
        '.demo-template'                     = 'Synthetic template for CI smoke builds. Never released.'
        '.claude/skills/macro-review/SKILL.md' = "# macro-review (demo)`n`nA placeholder: CI builds carry no real skill.`n"
        'indices-kb/tools/scale.py'          = "# demo placeholder`n"
        'indices-kb/config/scale.json'       = "{}`n"
        'indices-kb/state/.keep'             = ''
        'indices-kb/journal/.keep'           = ''
        'indices-kb/shots/.keep'             = ''
    }
    foreach ($rel in $files.Keys) {
        $p = Join-Path $tpl ($rel -replace '/', '\')
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $p) | Out-Null
        [IO.File]::WriteAllText($p, $files[$rel], (New-Object Text.UTF8Encoding $false))
    }
}
Say "template: $((Get-ChildItem -LiteralPath $tpl -Recurse -File -Force).Count) files in resources/vault-template"

# ---------------------------------------------------------------- 4. exe
$env:DESK_VERSION = $Version
# include_dir tracks the template's files, not the folder's listing: a file
# added or removed since the last build would not rebuild desk-app. Touch the
# module that embeds it so the template is always the one staged above.
(Get-Item -LiteralPath (Join-Path $rust 'crates\desk-app\src\vault_template.rs')).LastWriteTime = Get-Date
Push-Location $rust
try { Run cargo @('build', '--release', '-p', 'desk-ui', '--features', 'desk-app/vault-template') } finally { Pop-Location }
$exe = Join-Path $rust 'target\release\strategy-desk.exe'
$exeMb = (Get-Item -LiteralPath $exe).Length / 1MB

# ---------------------------------------------------------------- 5. NSIS
$makensis = (Get-Command makensis -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source)
if (-not $makensis) {
    foreach ($c in @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe")) {
        if (Test-Path -LiteralPath $c) { $makensis = $c; break }
    }
}
if (-not $makensis) { Die 'makensis not found (install NSIS 3: winget install NSIS.NSIS)' }

$outDir = Join-Path $root $Out
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$suffix = if ($Template -eq 'demo') { '-DEMO' } else { '' }
$name = "strategy-desk-$Version-x64-setup$suffix.exe"
$setup = Join-Path $outDir $name
$nsArgs = @(
    '-WX', '-V2',
    "/DVERSION=$Version", "/DVI_VERSION=$viVersion",
    "/DSRC_EXE=$exe", "/DSRC_TVMCP=$payload", "/DOUT_FILE=$setup",
    "/DSD_DIRNAME=$DirName"
)
$icon = Join-Path $root 'build\icon.ico'
if (Test-Path -LiteralPath $icon) { $nsArgs += "/DICON=$icon" }
$nsArgs += (Join-Path $rust 'packaging\installer.nsi')
Run $makensis $nsArgs

$sum = Sha256 $setup
# sha256sum format, ASCII, no newline: what the Electron releases carry and
# desk_app::update::logic::parse_sha256_file reads.
[IO.File]::WriteAllText("$setup.sha256", "$sum  $name", (New-Object Text.ASCIIEncoding))
$setupMb = (Get-Item -LiteralPath $setup).Length / 1MB

Say ('exe       {0,6:N1} MB  {1}' -f $exeMb, $exe)
Say ('installer {0,6:N1} MB  {1}' -f $setupMb, $setup)
Say "sha256    $sum"
if (-not $AllowOversize) {
    if ($exeMb -gt 15) { Die ('exe is {0:N1} MB, the budget is 15 MB' -f $exeMb) }
    if ($setupMb -gt 20) { Die ('installer is {0:N1} MB, the budget is 20 MB' -f $setupMb) }
}
