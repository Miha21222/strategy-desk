<#
.SYNOPSIS
  Builds the Rust desk's Windows installer: strategy-desk-<version>-x64-setup.exe + .sha256.

.DESCRIPTION
  The release build of Strategy Desk (docs/rust/TZ.md, stages 7-8). Every outside
  input is pinned in rust/packaging/pins.toml. Needs git, cargo and NSIS 3; no Node.

    1. uv      - the pinned wheel from PyPI, sha256-checked, unpacked into build/rust/uv/<ver>
                 (used here for `uv lock --check` only; the installer ships no uv).
    2. tvmcp   - the pinned commit of tvmcp_repo (a fresh shallow fetch, or -TvmcpSrc
                 if that checkout is clean and AT the pin), `uv lock --check` (a drifted
                 lock = a first run that cannot succeed on the trader's PC), then staged
                 into build/rust/tvmcp-payload (pyproject, uv.lock, README, LICENSE, src, scripts).
    3. template - `-Template owner`: the owner's vault, copied file by file from a fixed
                 list and scrubbed, into resources/vault-template (gitignored, NEVER
                 committed; see Stage-OwnerTemplate below). `-Template demo`: a synthetic
                 template (CI smoke only; the installer is named ...-setup-DEMO.exe, a name
                 the updater never picks).
    4. exe     - cargo build --release -p desk-ui --features desk-app/vault-template,
                 with DESK_VERSION=<version> (what the updater compares).
    5. NSIS    - makensis rust/packaging/installer.nsi, then the .sha256 (sha256sum format).

  Size gates (docs/rust/TEAM.md): exe <= 15 MB, installer <= 20 MB; -AllowOversize to pass anyway.
  Release builds happen on the owner's PC with -Template owner. Nothing here uploads anything.

  Saved as UTF-8 WITH BOM: the template texts below are Russian, and Windows
  PowerShell 5.1 reads a script without a BOM in the ANSI code page. Without it,
  5.1 usually cannot even parse this file (Cyrillic bytes 0x91-0x94 read as ANSI
  are curly quotes, which PowerShell takes for real ones: seen in the release
  smoke); a copy that does parse (or pwsh 7) is stopped by the check below.

.EXAMPLE
  ./scripts/rust/build-installer.ps1                         # the release: 0.3.0 from rust/Cargo.toml
  ./scripts/rust/build-installer.ps1 -Template demo          # what CI does
  ./scripts/rust/build-installer.ps1 -TemplateOnly           # stage the vault template and stop (to inspect it)
#>
[CmdletBinding()]
param(
    [ValidateSet('owner', 'demo')] [string] $Template = 'owner',
    # Default: the workspace version of rust/Cargo.toml (0.3.0).
    [string] $Version = '',
    # The owner's vault (else env SD_VAULT_SRC, else $DefaultVaultSrc below).
    [string] $VaultSrc = '',
    # A tvmcp checkout to use instead of a fresh fetch; must be clean and at the pin.
    [string] $TvmcpSrc = '',
    [string] $Out = 'release/rust',
    # The install folder, Start-menu shortcut and "Apps" name. Stays
    # 'Strategy Desk RS' in 0.3.0: the Electron desk (0.2.x) lives in
    # %LOCALAPPDATA%\Programs\Strategy Desk and stays installed during the
    # 0.3.0 switchover; a shared folder would let its uninstaller delete this
    # app. Updates install over the folder recorded in HKCU (InstallDirRegKey),
    # so a later rename needs a migration, not this flag.
    [string] $DirName = 'Strategy Desk RS',
    # Stage the vault template (step 3) and stop: no uv, no tvmcp, no build.
    [switch] $TemplateOnly,
    [switch] $AllowOversize
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$rust = Join-Path $root 'rust'
$work = Join-Path $root 'build\rust'
$utf8 = New-Object Text.UTF8Encoding $false

function Die([string] $msg) { Write-Host "[build-installer] $msg" -ForegroundColor Red; exit 1 }
function Say([string] $msg) { Write-Host "[build-installer] $msg" }
function Run([string] $exe, [string[]] $argv) {
    & $exe @argv
    if ($LASTEXITCODE -ne 0) { Die "$exe $($argv -join ' ') exited with $LASTEXITCODE" }
}
function Sha256([string] $path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant() }

$self = [IO.File]::ReadAllBytes($PSCommandPath)
if ($self.Length -lt 3 -or $self[0] -ne 0xEF -or $self[1] -ne 0xBB -or $self[2] -ne 0xBF) {
    Die "$PSCommandPath lost its UTF-8 BOM: Windows PowerShell 5.1 would garble the template's Russian text. Save it as 'UTF-8 with BOM'."
}

# ================================================================ the owner's vault template
# The minimal vault a trader needs for the macro-review cycle (skill macro-review +
# humanizer + indices-kb tools + configs), taken from the owner's vault and scrubbed
# of everything personal. Ported from scripts/stage-vault.mjs (git show v0.2.3:scripts/
# stage-vault.mjs): same lists, texts and scrub, byte-identical output, template
# version unchanged. Deliberately strict: a missing
# source file or a scrub hit (owner's paths, account names, secrets, Notion links)
# fails the build, because the alternative is a stranger's installer carrying the
# owner's data. The output is build output: resources/vault-template is gitignored
# and must never be committed.

$TemplateVersion = '3' # 2: + .claude/skills/humanizer (2026-10-13); 3: the .ps1 scripts carry a UTF-8 BOM (2026-10-14)
$DefaultVaultSrc = 'C:\Users\Admin\Documents\Obsidian Notes\Trading\Trading Strategy Assistant'

$Skill = '.claude/skills/macro-review/SKILL.md'
# The humanizer skill (MIT, github.com/blader/humanizer) the macro-review skill sends every paragraph through, with its license and the Russian notes.
$Humanizer = @('.claude/skills/humanizer/SKILL.md', '.claude/skills/humanizer/LICENSE', '.claude/skills/humanizer/ru.md', '.claude/skills/humanizer/glossary.md')
# Notes the skill cites by number; copied verbatim (resolved by their numeric prefix).
$NotePrefixes = @('20 - ', '22 - ', '23 - ')
$Tools = 'indices-kb/tools'
# macro_review.py and what it reaches, transitively (grep `^from|^import` in the tools).
$ToolFiles = @(
    'common.py', 'macro_review.py', 'calendar_check.py', 'regime.py', 'scale.py', 'levels.py',
    'structure.py', 'plan_build.py', 'bias.py', 'macro_shots.py', 'tv_plan_shots.py',
    'macro_review.ps1', 'macro_schedule.ps1', 'README.md'
)
# Local modules that may be imported by the tools; anything imported but not shipped fails the build.
$ToolModulesNotShipped = @('ib_sentinel', 'journal', 'account_check', 'tv_replay', 'tv_study', 'tv_view', 'tv_price', 'tv_shot', 'brief', 'smt')
$Config = 'indices-kb/config'
$ConfigFiles = @('scale.json', 'rules.json', 'day_rules.json', 'earnings.json')
$EmptyDirs = @('indices-kb/state', 'indices-kb/journal', 'indices-kb/shots', 'indices-kb/inbox', 'indices-kb/cache', 'Макро-обзоры')
# Journal markdown files: header only (text up to the first blank line of the real file).
$JournalHeaders = @('indices-kb/journal/lessons.md', 'indices-kb/journal/ideas.md')

# Exact-text rewrites applied to copied files so verbatim copies pass the scrub. Each entry
# must match, or the build fails: a source change that drops the phrase must be looked at.
$Rewrites = @{
    'indices-kb/tools/common.py'     = @(
        , @('(checkout of Miha21222/tradingview-mcp)', '(checkout of tradingview-mcp)')
    )
    'indices-kb/tools/plan_build.py' = @(
        , @('(SKILL.md ib-es, section «План в Notion»)', '(SKILL.md ib-es, the plan section)')
    )
    'indices-kb/tools/README.md'     = @(
        @('→ агент смотрит PNG → Notion. Скилл `.claude/skills/ib-plan/SKILL.md`.', '→ агент смотрит PNG. Скилл `.claude/skills/ib-plan/SKILL.md` (в шаблоне его нет).'),
        @('разделы «План в Notion» и «Терминология».', 'раздел «Терминология».')
    )
}

# The same for the notes, keyed by their prefix (a note's title may change, its number does not).
$NoteRewrites = @{
    '20 - ' = @(
        , @('В журнале сделок Notion и в индикаторе IB Setups', 'В журнале сделок и в индикаторе IB Setups')
    )
}

# Scrub: a hit in any output file fails the build (path:line is printed). .NET regexes,
# case-sensitive unless (?i).
$Scrub = @(
    @('owner home path', '(?i)C:\\+Users\\+Admin'),
    @('owner account name', '(?i)Kompotus'),
    @('owner github name', '(?i)Miha21222'),
    @('TV_SESSIONID with a value', 'TV_SESSIONID\s*=\s*["'']?[A-Za-z0-9]{6,}'),
    @('Notion', '(?i)notion'),
    @('collection:// link', '(?i)collection://'),
    @('hive-mind', '(?i)хайв|hive-mind|trading-hive'),
    @('wmux', '(?i)wmux'),
    @('gt-rag', '(?i)gt-rag|gt-database')
)
$ScrubSkipExt = @('.png', '.jpg', '.jpeg', '.gif', '.webp', '.ico')

# Paths in this section are vault-relative with '/', as in template.json; .NET takes
# '/' on Windows too.
function TplSrcPath([string] $src, [string] $rel) { [IO.Path]::Combine($src, $rel) }

function TplMust([string] $src, [string] $rel) {
    $p = TplSrcPath $src $rel
    if (-not (Test-Path -LiteralPath $p)) { Die "vault template: required source file is missing: $rel" }
    return $p
}

function TplNoteByPrefix([string] $src, [string] $prefix) {
    $names = @([IO.Directory]::GetFileSystemEntries($src) | ForEach-Object { [IO.Path]::GetFileName($_) } |
            Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) -and $_.EndsWith('.md', [StringComparison]::Ordinal) })
    if ($names.Count -ne 1) { Die "vault template: expected exactly one note `"$prefix…md`" in $src, found $($names.Count)" }
    return $names[0]
}

function TplSourceStamp([string] $src) {
    $out = $null
    $eap = $ErrorActionPreference
    # git's stderr must not turn into a terminating error (Windows PowerShell 5.1 does
    # that for a native command's stderr under 'Stop'); no repository = the fallback.
    $ErrorActionPreference = 'Continue'
    try {
        $out = & git -C $src log -1 '--format=%H %cI' 2>$null
        if ($LASTEXITCODE -ne 0) { $out = $null }
    } catch { $out = $null } finally { $ErrorActionPreference = $eap }
    if ($out) { return ([string]::Join("`n", @($out))).Trim() }
    $latest = [DateTime]::MinValue
    foreach ($f in @($Skill) + @($ToolFiles | ForEach-Object { "$Tools/$_" })) {
        $t = [IO.File]::GetLastWriteTimeUtc((TplSrcPath $src $f))
        if ($t -gt $latest) { $latest = $t }
    }
    return 'mtime ' + $latest.ToString('yyyy-MM-dd\THH:mm:ss.fff\Z', [Globalization.CultureInfo]::InvariantCulture)
}

# All `from X import` / `import X` module roots of a tool file, top-level or indented.
function TplImportedModules([string] $text) {
    $mods = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
    foreach ($m in [regex]::Matches($text, '(?m)^\s*(?:from\s+([A-Za-z0-9_.]+)\s+import|import\s+([A-Za-z0-9_.]+))')) {
        $name = if ($m.Groups[1].Success) { $m.Groups[1].Value } else { $m.Groups[2].Value }
        [void] $mods.Add($name.Split('.')[0])
    }
    return , $mods
}

function TplCheckToolImports([string] $src) {
    $shipped = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
    foreach ($f in $ToolFiles) { if ($f.EndsWith('.py', [StringComparison]::Ordinal)) { [void] $shipped.Add($f.Substring(0, $f.Length - 3)) } }
    $notShipped = New-Object 'System.Collections.Generic.HashSet[string]' ([StringComparer]::Ordinal)
    foreach ($m in $ToolModulesNotShipped) { [void] $notShipped.Add($m) }
    foreach ($f in $ToolFiles) {
        if (-not $f.EndsWith('.py', [StringComparison]::Ordinal)) { continue }
        $text = [IO.File]::ReadAllText((TplMust $src "$Tools/$f"), $utf8)
        foreach ($mod in (TplImportedModules $text)) {
            $local = Test-Path -LiteralPath (TplSrcPath $src "$Tools/$mod.py")
            if ($notShipped.Contains($mod) -or ($local -and -not $shipped.Contains($mod))) {
                Die "vault template: $Tools/$f imports local module `"$mod`" that the template does not ship; add it to `$ToolFiles"
            }
        }
    }
}

# The title and the explanatory paragraph that follows it (each ends at a blank line).
function TplHeaderOf([string] $text) {
    $norm = $text
    if ($norm.Length -gt 0 -and $norm[0] -eq [char] 0xFEFF) { $norm = $norm.Substring(1) }
    $norm = $norm.Replace("`r`n", "`n")
    $i = $norm.IndexOf("`n`n", [StringComparison]::Ordinal)
    $head = if ($i -ge 0) { $norm.Substring(0, $i) } else { $norm }
    $rest = if ($i -ge 0) { $norm.Substring($i + 2) } else { '' }
    $j = $rest.IndexOf("`n`n", [StringComparison]::Ordinal)
    $para = if ($j -ge 0) { $rest.Substring(0, $j) } else { $rest }
    return "$head`n`n$($para.Trim())`n`n"
}

# Section «## 2. …» of the owner's AGENTS.md, without the hive-mind cross-reference.
function TplStyleSection([string] $src) {
    $text = [IO.File]::ReadAllText((TplMust $src 'AGENTS.md'), $utf8).Replace("`r`n", "`n")
    $m = [regex]::Match($text, '(?m)^## 2\. [^\n]*\n([\s\S]*?)(?=^## )')
    if (-not $m.Success) { Die 'vault template: AGENTS.md: section "## 2." not found' }
    $body = $m.Groups[1].Value.Trim()
    return [regex]::Replace($body, '\s*Таблица конфликтов:[^\n]*', '')
}

function TplWriteBytes([string] $out, [string] $rel, [byte[]] $bytes) {
    $to = [IO.Path]::Combine($out, $rel)
    [void] [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($to))
    [IO.File]::WriteAllBytes($to, $bytes)
    $script:tplFiles.Add($rel)
}

function TplWriteText([string] $out, [string] $rel, [string] $text) { TplWriteBytes $out $rel $utf8.GetBytes($text) }

function TplCopyFile([string] $src, [string] $out, [string] $rel) {
    $bytes = [IO.File]::ReadAllBytes((TplMust $src $rel))
    $rules = @()
    if ($Rewrites.ContainsKey($rel)) { $rules += $Rewrites[$rel] }
    foreach ($prefix in $NoteRewrites.Keys) {
        if ($rel.StartsWith($prefix, [StringComparison]::Ordinal)) { $rules += $NoteRewrites[$prefix] }
    }
    if ($rules.Count -gt 0) {
        # GetString keeps a BOM as U+FEFF and GetBytes writes it back: bytes in = bytes out.
        $s = $utf8.GetString($bytes)
        foreach ($rule in $rules) {
            if (-not $s.Contains($rule[0])) { Die "vault template: ${rel}: expected text for rewrite not found: $($rule[0])" }
            $s = $s.Replace($rule[0], $rule[1])
        }
        $bytes = $utf8.GetBytes($s)
    }
    # Windows PowerShell 5.1 reads a .ps1 without a BOM in the ANSI code page, and
    # the launcher's Russian window titles come out as mojibake (issue #12).
    $hasBom = $bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF
    if ($rel.EndsWith('.ps1', [StringComparison]::Ordinal) -and -not $hasBom) {
        try { [void] (New-Object Text.UTF8Encoding $false, $true).GetString($bytes) }
        catch { Die "vault template: ${rel}: not valid UTF-8, so a BOM would corrupt it; save the script as UTF-8 first" }
        $bytes = [byte[]] (@(0xEF, 0xBB, 0xBF) + $bytes)
    }
    TplWriteBytes $out $rel $bytes
}

function TplScrub([string] $out) {
    $hits = New-Object 'System.Collections.Generic.List[string]'
    $full = (Resolve-Path -LiteralPath $out).Path
    foreach ($file in (Get-ChildItem -LiteralPath $full -Recurse -File -Force)) {
        if ($ScrubSkipExt -contains $file.Extension.ToLowerInvariant()) { continue }
        $rel = $file.FullName.Substring($full.Length).TrimStart('\', '/')
        $lines = [regex]::Split([IO.File]::ReadAllText($file.FullName, $utf8), '\r?\n')
        for ($n = 0; $n -lt $lines.Length; $n++) {
            foreach ($s in $Scrub) {
                if ([regex]::IsMatch($lines[$n], $s[1])) {
                    $line = $lines[$n].Trim()
                    if ($line.Length -gt 120) { $line = $line.Substring(0, 120) }
                    $hits.Add("${rel}:$($n + 1): $($s[0]): $line")
                }
            }
        }
    }
    if ($hits.Count -gt 0) {
        foreach ($h in $hits) { Write-Host "[build-installer] scrub hit $h" -ForegroundColor Red }
        Die "vault template: $($hits.Count) scrub hit(s); the template was left in place for inspection"
    }
}

# A JSON string the way JSON.stringify writes it (non-ASCII stays as it is).
function TplJsonStr([string] $s) {
    $sb = New-Object Text.StringBuilder
    [void] $sb.Append('"')
    foreach ($c in $s.ToCharArray()) {
        switch ([int] $c) {
            0x22 { [void] $sb.Append('\"') }
            0x5C { [void] $sb.Append('\\') }
            0x08 { [void] $sb.Append('\b') }
            0x0C { [void] $sb.Append('\f') }
            0x0A { [void] $sb.Append('\n') }
            0x0D { [void] $sb.Append('\r') }
            0x09 { [void] $sb.Append('\t') }
            default {
                if ([int] $c -lt 0x20) { [void] $sb.Append(('\u{0:x4}' -f [int] $c)) } else { [void] $sb.Append($c) }
            }
        }
    }
    [void] $sb.Append('"')
    return $sb.ToString()
}

# Neutral values = the defaults in common.py settings(); the trader fills in his own.
$TplSettingsJson = @'
{
  "_comment": "Настройки инструментов. Заполни под себя: symbol_live — твой живой фид (CFD/фьючерс у твоего брокера), prop — твой счёт: name (брокер/проп), account (размер счёта), risk_pct (риск на сделку, %), daily_loss_limit_pct (дневной лимит, %). Баланс и номера счетов сюда не писать.",
  "symbol_ref": "CME_MINI:ES1!",
  "symbol_live": "PEPPERSTONE:US500",
  "symbol_smt": "CME_MINI:NQ1!",
  "prop": {
    "name": "",
    "instrument": "SPX500",
    "contract_size": 50,
    "account": 10000,
    "risk_pct": 1,
    "daily_loss_limit_pct": 2
  },
  "adr_days": 5,
  "stale_seconds_live": 180
}
'@

$TplAgentsMd = @'
# AGENTS.md — онбординг агента (Claude Code и любой другой)

Это папка трейдера в его Obsidian-vault. Здесь живут заметки, настройки и скрипты макро-обзора перед открытием Европы и США и итога дня. Ты — ассистент по анализу. **Сделки не открываешь, не ведёшь, не закрываешь.** Выход агента — анализ, стрелка, план сессии, уроки, код.

Прочитай этот файл целиком, затем скилл `.claude/skills/macro-review/SKILL.md` — он описывает весь цикл.

## 1. Что здесь

| Что | Где | Зачем |
|---|---|---|
| Скилл macro-review | `.claude/skills/macro-review/SKILL.md` | обзор 09:30 (Европа: FDAX) и 16:00 (США: ES) по Киеву, итог дня 20:00 |
| Правила IB-сетапов | `{{NOTE20}}` | что торгуем и когда не торгуем |
| Шкала LONG / SHORT | `{{NOTE22}}` | как считается стрелка, доли факторов, цикл обратной связи |
| Strategy Desk | `{{NOTE23}}` | как приложение и агент дополняют трейдера |
| Инструменты | `indices-kb/tools/` (`README.md` там) | сбор фактов, шкала, фаза рынка, снимки уровней |
| Настройки | `indices-kb/config/` | `settings.json` — счёт и фиды трейдера, `scale.json` — доли факторов, `rules.json`, `day_rules.json`, `earnings.json` |
| Состояние дня | `indices-kb/state/` | JSON-файлы обзоров (`macro_*`, `scale_*`, `regime_*`, `review_*`) — их читает Strategy Desk |
| Журнал | `indices-kb/journal/` | `lessons.md` — уроки вечерних разборов, `ideas.md` — идеи на проверке, CSV со счётом факторов |
| Снимки | `indices-kb/shots/` | картинки уровней с TradingView по дням |
| Кэш баров | `indices-kb/cache/` | CSV, накапливается сам; можно удалить — скачается заново |
| Заметки обзоров | `Макро-обзоры/` | `<дата> Европа.md`, `<дата> США.md`, `<дата> Итог дня.md` |

## 2. Язык и стиль

{{STYLE}}

## 3. Окружение

- Windows, PowerShell. Python для скриптов: `MACRO_PYTHON`, если задан (Strategy Desk ставит его на свой venv с pandas, smartmoneyconcepts, tvmcp), иначе `python` с PATH.
- Env `TV_SESSIONID` (cookie TradingView) — выставляет Strategy Desk. **Значение никуда не писать.**
- TradingView Desktop с CDP: `TV_CDP_URL` (по умолчанию `http://127.0.0.1:9223`). Нет TradingView — обзор идёт без картинок.
- Все скрипты запускаются из `indices-kb/tools/`: `python macro_review.py collect --region eu` и так далее по скиллу.
- Запуск по расписанию — Планировщик Windows («Trading Macro EU», «Trading Macro US», «Trading Review»), регистрирует Strategy Desk или `macro_schedule.ps1`.

## 4. Скиллы

- `macro-review` — единственный скилл в этой папке: `/macro-review eu`, `/macro-review us`, `/macro-review review`.

## 5. Жёсткие правила

1. Не торговать и не имитировать торговлю. Анализ и вердикт.
2. Числа в вердиктах и планах — только из state-файлов и баров. Не из головы.
3. Секреты (cookie, токены, номера счетов, баланс) не писать в файлы, логи, коммиты, чаты.
4. Не выдумывать уровни — только из данных; не перерисовывать то, что уже показывают индикаторы трейдера.
5. Доли в `config/scale.json` не менять без явного «да» трейдера.
6. Решение по сделке — всегда за трейдером. Агент говорит, что видит, и почему; не уговаривает.
'@

$TplClaudeMd = @'
# CLAUDE.md — Strategy Desk vault

Общий онбординг — `AGENTS.md` (читать первым). Здесь только специфика Claude Code.

- Скилл `macro-review` в `.claude/skills/macro-review/SKILL.md`: `/macro-review eu` (FDAX, 09:30), `/macro-review us` (ES, 16:00), `/macro-review review` (итог дня 20:00). Заметки — в `Макро-обзоры/`, состояние — `indices-kb/state/`, уроки — `indices-kb/journal/lessons.md`.
- Python для скриптов: `MACRO_PYTHON` (его ставит Strategy Desk), иначе `python` с PATH. Env `TV_SESSIONID` и `TV_CDP_URL` — тоже от Strategy Desk; их значения никуда не писать.
- Содержательные тексты для трейдера — простой русский по правилам `AGENTS.md` §2: сначала вывод, потом одна причина.
'@

$TplReadmeMd = @'
# Папка Strategy Desk

Это рабочая папка твоего макро-обзора. Её создал Strategy Desk; Obsidian открывает её как vault, Claude Code — как проект (`CLAUDE.md`, `AGENTS.md`).

## Что здесь

- `Макро-обзоры/` — сюда ложатся обзоры: `<дата> Европа.md` (09:30), `<дата> США.md` (16:00), `<дата> Итог дня.md` (20:00). Читай их здесь или в приложении.
- `indices-kb/journal/` — `lessons.md` (уроки вечерних разборов), `ideas.md` (идеи на проверке) и CSV со счётом факторов. Это память цикла — не удаляй.
- `indices-kb/config/` — настройки. `settings.json` заполни под себя (фид, размер счёта, риск). `scale.json` — доли факторов шкалы: менять по итогам месяца, не на эмоциях.
- `indices-kb/state/` — машинные файлы обзоров, их читает приложение. Не редактируй руками.
- `indices-kb/cache/`, `indices-kb/shots/` — кэш баров и картинки уровней. Можно чистить, восстановятся.
- `indices-kb/tools/` — скрипты обзора. Не трогай, обновляет приложение.
- `.claude/skills/macro-review/` — инструкция агенту. Заметки `20 - …`, `22 - …`, `23 - …` — правила и устройство шкалы, на них ссылается скилл.

## Что не удалять

`indices-kb/journal/`, `indices-kb/config/`, `indices-kb/tools/`, `.claude/`, заметки 20 / 22 / 23 и `AGENTS.md` / `CLAUDE.md`.

## Секреты

Cookie TradingView (`TV_SESSIONID`) и всё прочее приложение держит у себя и передаёт скриптам через окружение. В файлы этой папки их не писать.
'@

function Stage-OwnerTemplate([string] $out) {
    $given = $VaultSrc
    if (-not $given) { $given = $env:SD_VAULT_SRC }
    if ($given) { $given = $given.Trim() }
    if (-not $given) { $given = $DefaultVaultSrc }
    $src = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($given)
    if (-not (Test-Path -LiteralPath (TplSrcPath $src $Skill))) {
        Die "vault template: no vault at $src (expected $Skill). Pass -VaultSrc <vault> or set SD_VAULT_SRC."
    }
    Say "vault template: source $src"
    TplCheckToolImports $src
    $notes = @($NotePrefixes | ForEach-Object { TplNoteByPrefix $src $_ })
    $required = @($Skill) + $Humanizer + $notes + @($ToolFiles | ForEach-Object { "$Tools/$_" }) +
        @($ConfigFiles | ForEach-Object { "$Config/$_" }) + @("$Config/settings.json") + $JournalHeaders + @('AGENTS.md')
    foreach ($f in $required) { [void] (TplMust $src $f) }

    if (Test-Path -LiteralPath $out) { Remove-Item -Recurse -Force -LiteralPath $out }
    [void] [IO.Directory]::CreateDirectory($out)
    $script:tplFiles = New-Object 'System.Collections.Generic.List[string]'

    TplCopyFile $src $out $Skill
    foreach ($f in $Humanizer) { TplCopyFile $src $out $f }
    foreach ($n in $notes) { TplCopyFile $src $out $n }
    foreach ($f in $ToolFiles) { TplCopyFile $src $out "$Tools/$f" }
    foreach ($f in $ConfigFiles) { TplCopyFile $src $out "$Config/$f" }
    TplWriteText $out "$Config/settings.json" ($TplSettingsJson.Replace("`r`n", "`n") + "`n")
    foreach ($d in $EmptyDirs) { TplWriteText $out "$d/.keep" '' }
    foreach ($j in $JournalHeaders) { TplWriteText $out $j (TplHeaderOf ([IO.File]::ReadAllText((TplMust $src $j), $utf8))) }
    $agents = $TplAgentsMd.Replace("`r`n", "`n").Replace('{{NOTE20}}', $notes[0]).Replace('{{NOTE22}}', $notes[1]).Replace('{{NOTE23}}', $notes[2])
    # The style section last: the owner's text is never searched for placeholders.
    TplWriteText $out 'AGENTS.md' ($agents.Replace('{{STYLE}}', (TplStyleSection $src)) + "`n")
    TplWriteText $out 'CLAUDE.md' ($TplClaudeMd.Replace("`r`n", "`n") + "`n")
    TplWriteText $out 'README.md' ($TplReadmeMd.Replace("`r`n", "`n") + "`n")

    TplScrub $out

    $files = $script:tplFiles.ToArray()
    [Array]::Sort($files, [StringComparer]::Ordinal)
    $builtAt = [DateTime]::UtcNow.ToString('yyyy-MM-dd\THH:mm:ss.fff\Z', [Globalization.CultureInfo]::InvariantCulture)
    $json = "{`n  `"version`": $(TplJsonStr $TemplateVersion),`n  `"built_at`": $(TplJsonStr $builtAt),`n" +
        "  `"source_commit_or_date`": $(TplJsonStr (TplSourceStamp $src)),`n  `"files`": [`n" +
        [string]::Join(",`n", @($files | ForEach-Object { '    ' + (TplJsonStr $_) })) + "`n  ]`n}`n"
    TplWriteText $out 'template.json' $json
    Say "vault template: $($script:tplFiles.Count) files -> $out"
}

function Stage-DemoTemplate([string] $out) {
    if (Test-Path -LiteralPath $out) { Remove-Item -Recurse -Force -LiteralPath $out }
    $files = [ordered]@{
        '.demo-template'                       = 'Synthetic template for CI smoke builds. Never released.'
        '.claude/skills/macro-review/SKILL.md' = "# macro-review (demo)`n`nA placeholder: CI builds carry no real skill.`n"
        'indices-kb/tools/scale.py'            = "# demo placeholder`n"
        'indices-kb/config/scale.json'         = "{}`n"
        'indices-kb/state/.keep'               = ''
        'indices-kb/journal/.keep'             = ''
        'indices-kb/shots/.keep'               = ''
    }
    foreach ($rel in $files.Keys) {
        $p = [IO.Path]::Combine($out, $rel)
        [void] [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($p))
        [IO.File]::WriteAllText($p, $files[$rel], $utf8)
    }
}

# ================================================================ pins
$pinsText = Get-Content -Raw -LiteralPath (Join-Path $rust 'packaging\pins.toml')
function Pin([string] $key) {
    $m = [regex]::Match($pinsText, '(?m)^\s*' + [regex]::Escape($key) + '\s*=\s*"([^"]*)"\s*$')
    if (-not $m.Success) { Die "rust/packaging/pins.toml has no $key" }
    return $m.Groups[1].Value
}

# ================================================================ version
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

# ================================================================ 3. template (first: it is the step that can refuse the owner's data)
$tpl = Join-Path $root 'resources\vault-template'
if ($Template -eq 'owner') {
    Stage-OwnerTemplate $tpl
    if (Test-Path -LiteralPath (Join-Path $tpl '.demo-template')) { Die 'resources/vault-template is the demo one' }
} else {
    Stage-DemoTemplate $tpl
}
Say "template: $((Get-ChildItem -LiteralPath $tpl -Recurse -File -Force).Count) files in resources/vault-template"
if ($TemplateOnly) { Say 'template only: stopping before uv, tvmcp, cargo and NSIS'; exit 0 }

New-Item -ItemType Directory -Force -Path $work | Out-Null

# ================================================================ 1. uv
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

# ================================================================ 2. tvmcp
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
[IO.File]::WriteAllText((Join-Path $payload 'STAGED.json'), ($staged | ConvertTo-Json), $utf8)

# ================================================================ 4. exe
$env:DESK_VERSION = $Version
# include_dir tracks the template's files, not the folder's listing: a file
# added or removed since the last build would not rebuild desk-app. Touch the
# module that embeds it so the template is always the one staged above.
(Get-Item -LiteralPath (Join-Path $rust 'crates\desk-app\src\vault_template.rs')).LastWriteTime = Get-Date
Push-Location $rust
try { Run cargo @('build', '--release', '-p', 'desk-ui', '--features', 'desk-app/vault-template') } finally { Pop-Location }
$exe = Join-Path $rust 'target\release\strategy-desk.exe'
$exeMb = (Get-Item -LiteralPath $exe).Length / 1MB

# ================================================================ 5. NSIS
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
    "/DSRC_EXE=$exe", "/DSRC_TVMCP=$payload", "/DSRC_SKILLS=$(Join-Path $root 'skills')", "/DOUT_FILE=$setup",
    "/DSD_DIRNAME=$DirName"
)
$icon = Join-Path $rust 'packaging\icon.ico'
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
