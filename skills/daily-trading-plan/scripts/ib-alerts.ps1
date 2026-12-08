# IB Setups Checklist [GT] - create TradingView alerts on every chart that carries the indicator.
# Windows + TradingView Desktop. Run through «IB Setups - алерты.cmd». Nothing is sent anywhere:
# the script only clicks buttons inside your own TradingView over the local debug port (127.0.0.1).
# -Auto (for the daily-trading-plan skill): no questions, TradingView must already run with the port,
#   only the charts given by -Symbols (and, if given, only in the CDP targets -Targets), only their old alerts are deleted,
#   nothing is done while the TradingView window is in focus (exit 3), the tab that was open is shown again at the end.
#   Exit codes: 0 all created, 3 TradingView in focus - nothing touched, 4 some alerts not created, 1 error.
param([int]$Port = 9223, [switch]$Yes, [switch]$KeepPort, [switch]$Auto, [string]$Symbols = '', [string]$Targets = '')
if ($Auto) { $Yes = [switch]$true; $KeepPort = [switch]$true }
$SymList = @($Symbols -split '[,; ]+' | Where-Object { $_ })
$TgtList = @($Targets -split '[,; ]+' | Where-Object { $_ })
if ($Auto -and $SymList.Count -eq 0) { Write-Host 'В режиме -Auto нужен -Symbols, например -Symbols FDAX1!,FESX1!' -ForegroundColor Red; exit 1 }

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch {}
# Full run log next to the script: send debug\log-*.txt (and the screenshots there) if something goes wrong
try {
    $logDir = Join-Path $PSScriptRoot 'debug'
    if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir | Out-Null }
    Start-Transcript -Path (Join-Path $logDir ('log-' + (Get-Date -Format 'yyyy-MM-dd_HH-mm-ss') + '.txt')) | Out-Null
} catch {}
$Base = "http://127.0.0.1:$Port"
$script:cid = 0

# Button texts in the TradingView interface (Russian, English, Ukrainian)
$L = @{
    createAlert = @('Создать оповещение', 'Create alert', 'Створити сповіщення')
    price       = @('Цена', 'Price', 'Ціна')
    create      = @('Создать', 'Create', 'Створити')
    delete      = @('Удалить', 'Delete', 'Видалити', 'Remove')
    alertsTab   = @('Оповещения', 'Alerts', 'Сповіщення')
    notSave     = @('Не сохранять', "Don't save", 'Не зберігати')
}
function J($o) { ConvertTo-Json -InputObject $o -Compress -Depth 5 }

function Say([string]$t, [string]$c = 'Gray') { Write-Host $t -ForegroundColor $c }
function Ask([string]$q) {
    if ($Yes) { return $true }
    $a = Read-Host "$q (д/н)"
    return ($a -match '^(д|да|y|yes)$')
}
function Stop-Tool([string]$t, [int]$code = 1) { Say $t 'Red'; try { Stop-Transcript | Out-Null } catch {}; if (-not $Auto) { Read-Host 'Нажмите Enter, чтобы закрыть' }; exit $code }

# Is the TradingView window in the foreground (the owner is working in it)?
function Test-TvFocused {
    try {
        if (-not ('TvFg' -as [type])) {
            Add-Type -Namespace '' -Name 'TvFg' -MemberDefinition '[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);'
        }
        $h = [TvFg]::GetForegroundWindow(); $fpid = [uint32]0
        [TvFg]::GetWindowThreadProcessId($h, [ref]$fpid) | Out-Null
        $pr = Get-Process -Id $fpid -ErrorAction SilentlyContinue
        return ($pr -and $pr.ProcessName -like 'TradingView*')
    } catch { return $false }
}

# ---------- CDP (Chrome DevTools Protocol) over a WebSocket ----------
# Windows PowerShell 5.1 returns the JSON array as ONE pipeline object: unroll it
function Get-Targets { $r = Invoke-RestMethod -Uri "$Base/json" -TimeoutSec 3; $r | ForEach-Object { $_ } }

function Open-Cdp($target) {
    $ws = New-Object System.Net.WebSockets.ClientWebSocket
    $ws.ConnectAsync([Uri]$target.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
    return $ws
}
function Close-Cdp($ws) { try { $ws.CloseAsync('NormalClosure', '', [Threading.CancellationToken]::None).Wait(3000) | Out-Null } catch {} ; $ws.Dispose() }

function Receive-Cdp($ws) {
    $buf = New-Object byte[] 65536
    $ms = New-Object IO.MemoryStream
    do {
        $seg = New-Object 'ArraySegment[byte]' -ArgumentList (, $buf)
        $t = $ws.ReceiveAsync($seg, [Threading.CancellationToken]::None)
        if (-not $t.Wait(30000)) { throw 'TradingView не отвечает (30 с)' }
        $ms.Write($buf, 0, $t.Result.Count)
    } until ($t.Result.EndOfMessage)
    return [Text.Encoding]::UTF8.GetString($ms.ToArray())
}

function Send-Cdp($ws, [string]$method, $params) {
    $script:cid++
    $id = $script:cid
    $msg = J @{ id = $id; method = $method; params = $params }
    $bytes = [Text.Encoding]::UTF8.GetBytes($msg)
    $seg = New-Object 'ArraySegment[byte]' -ArgumentList (, $bytes)
    $ws.SendAsync($seg, 'Text', $true, [Threading.CancellationToken]::None).Wait()
    while ($true) {
        $o = (Receive-Cdp $ws) | ConvertFrom-Json
        if ($o.id -eq $id) { return $o }
    }
}

# Evaluate JS in the page. Code that returns JSON.stringify(...) comes back as an object.
function Js($ws, [string]$code) {
    $r = Send-Cdp $ws 'Runtime.evaluate' @{ expression = $code; returnByValue = $true; awaitPromise = $true }
    if ($r.result.exceptionDetails) { throw ('Ошибка JS: ' + (J $r.result.exceptionDetails.exception.description)) }
    $v = $r.result.result.value
    if ($v -is [string] -and ($v.StartsWith('{') -or $v.StartsWith('['))) { return ($v | ConvertFrom-Json) }
    return $v
}

function Click($ws, $pt, [string]$button = 'left') {
    Send-Cdp $ws 'Input.dispatchMouseEvent' @{ type = 'mouseMoved'; x = $pt.x; y = $pt.y } | Out-Null
    Send-Cdp $ws 'Input.dispatchMouseEvent' @{ type = 'mousePressed'; x = $pt.x; y = $pt.y; button = $button; clickCount = 1 } | Out-Null
    Send-Cdp $ws 'Input.dispatchMouseEvent' @{ type = 'mouseReleased'; x = $pt.x; y = $pt.y; button = $button; clickCount = 1 } | Out-Null
}

# Centre of the first visible element found by a JS expression, or $null
function Pt($ws, [string]$expr) {
    $code = "(() => { const e = $expr; if (!e) return 'null'; const q = e.getBoundingClientRect(); return JSON.stringify({x: q.x + q.width/2, y: q.y + q.height/2}); })()"
    $r = Js $ws $code
    if ($r -is [string]) { return $null }
    return $r
}
# A visible leaf element (or button) whose text is one of $texts
function ByText([string[]]$texts, [string]$sel = 'button, [role=tab], [role=button], [role=option], [role=menuitem], span, div, label, td') {
    return "[...document.querySelectorAll($(J $sel))].find(e => $(J $texts).includes((e.textContent || '').trim()) && e.getBoundingClientRect().width > 0 && (e.tagName === 'BUTTON' || e.childElementCount === 0))"
}

# ---------- 1. TradingView with the debug port ----------
function Find-TvExe {
    $pkg = Get-AppxPackage -Name 'TradingView.Desktop' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($pkg) { $p = Join-Path $pkg.InstallLocation 'TradingView.exe'; if (Test-Path $p) { return $p } }
    foreach ($p in @("$env:LOCALAPPDATA\Programs\TradingView\TradingView.exe", "$env:ProgramFiles\TradingView\TradingView.exe")) { if (Test-Path $p) { return $p } }
    return $null
}

function Test-Port { try { Get-Targets | Out-Null; return $true } catch { return $false } }

Say ''
Say 'IB Setups Checklist [GT] — создание алертов' 'Cyan'
Say ''

if ($Auto -and -not (Test-Port)) { Stop-Tool "TradingView не отвечает на порту $Port. В режиме -Auto инструмент его не перезапускает." }
if ($Auto -and (Test-TvFocused)) { Stop-Tool 'Окно TradingView в фокусе — владелец работает в нём. Ничего не трогаю, повторить позже.' 3 }
if (-not (Test-Port)) {
    $exe = Find-TvExe
    if (-not $exe) { Stop-Tool 'Не нашёл TradingView Desktop. Инструмент работает только с приложением TradingView для Windows.' }
    $running = @(Get-Process TradingView -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 })
    if ($running.Count -gt 0) {
        Say 'TradingView открыт без порта управления. Его нужно закрыть и открыть заново (20–30 секунд).' 'Yellow'
        if (-not (Ask 'Перезапустить TradingView сейчас?')) { Stop-Tool 'Отменено.' }
        $running | ForEach-Object { $_.CloseMainWindow() | Out-Null }
        for ($i = 0; $i -lt 30 -and @(Get-Process TradingView -ErrorAction SilentlyContinue).Count -gt 0; $i++) { Start-Sleep 1 }
        if (@(Get-Process TradingView -ErrorAction SilentlyContinue).Count -gt 0) { Stop-Tool 'TradingView не закрылся. Закройте его вручную и запустите инструмент снова.' }
    }
    Say 'Запускаю TradingView…'
    # TradingView writes its debug log to stdout: keep it out of this window
    Start-Process -FilePath $exe -ArgumentList "--remote-debugging-port=$Port" -RedirectStandardOutput "$env:TEMP\tradingview-out.log" -RedirectStandardError "$env:TEMP\tradingview-err.log"
    $ok = $false
    for ($i = 0; $i -lt 60; $i++) {
        Start-Sleep 1
        if (Test-Port) { if (@(Get-Targets | Where-Object { $_.type -eq 'page' -and $_.url -match '/chart/' }).Count -gt 0) { $ok = $true; break } }
    }
    if (-not $ok) { Stop-Tool 'TradingView не открыл графики за минуту. Войдите в аккаунт, откройте график и запустите инструмент снова.' }
    Say 'Жду, пока загрузятся графики…'
    Start-Sleep 20
}

# ---------- 2. Charts with IB Setups ----------
$PANES = @'
(() => { const a = window.TradingViewApi; if (!a || typeof a.chartsCount !== 'function') return JSON.stringify({err: 'no api ' + location.href + ' ' + typeof a}); const out = [];
  for (let i = 0; i < a.chartsCount(); i++) { const c = a.chart(i);
    for (const s of c.getAllStudies().filter(s => /IB Setups/.test(s.name))) {
      const st = c.getStudyById(s.id); const meta = st._study.metaInfo().inputs || []; const nm = {}; for (const m of meta) nm[m.id] = m.name;
      const v = {}; for (const x of st.getInputValues()) if (nm[x.id]) v[nm[x.id]] = x.value;
      const pick = rx => { const k = Object.keys(v).find(k => rx.test(k)); return k ? v[k] : null; };
      out.push({pane: i, symbol: c.symbol(), eu: pick(/^BIAS Европа/), us: pick(/^BIAS США/), ot: pick(/^BIAS Брит/), day: pick(/задан на день/), send: pick(/Что присылать/)});
      break; } }
  return JSON.stringify({active: a.activeChart().symbol(), panes: out}); })()
'@

$charts = @()
foreach ($t in (Get-Targets | Where-Object { $_.type -eq 'page' -and $_.url -match '/chart/' })) {
    if ($TgtList.Count -gt 0 -and -not ($TgtList -contains $t.id)) { continue }
    $ws = Open-Cdp $t
    try {
        $r = Js $ws $PANES
        if ($r.err) { Say "  пропускаю: $($r.err)" 'DarkGray'; continue }
        foreach ($p in @($r.panes)) { $charts += [pscustomobject]@{ target = $t; pane = $p.pane; symbol = $p.symbol; short = ($p.symbol -split ':')[-1]; eu = $p.eu; us = $p.us; ot = $p.ot; day = $p.day; send = $p.send } }
    } finally { Close-Cdp $ws }
}
if ($SymList.Count -gt 0) {
    $charts = @($charts | Where-Object { $SymList -contains $_.short })
    $miss = @($SymList | Where-Object { -not (@($charts | ForEach-Object { $_.short }) -contains $_) })
    if ($miss.Count -gt 0) { Say ('Не нашёл графика с индикатором для: ' + ($miss -join ', ')) 'Yellow' }
}
if ($charts.Count -eq 0) { Stop-Tool 'Ни на одном открытом графике нет индикатора IB Setups Checklist [GT]. Добавьте его на графики и запустите инструмент снова.' }

$wd = @('Вс', 'Пн', 'Вт', 'Ср', 'Чт', 'Пт', 'Сб')[[int](Get-Date).DayOfWeek]
Say 'Графики с индикатором:' 'Cyan'
foreach ($c in $charts) {
    $line = "  {0,-10} BIAS: Европа {1}, США {2}, другое {3}; день: {4}; присылать: {5}" -f $c.short, $c.eu, $c.us, $c.ot, $c.day, $c.send
    $warn = ''
    if ($c.day -and $c.day -ne 'Любой' -and $c.day -ne $wd) { $warn = "   ! BIAS задан на «$($c.day)», а сегодня «$wd»: сегодня алерт будет молчать" }
    if ($c.eu -eq 'Нет' -and $c.us -eq 'Нет' -and $c.ot -eq 'Нет') { $warn = '   ! BIAS не выставлен: сетапов не будет, алерт будет молчать' }
    Say $line
    if ($warn) { Say $warn 'Yellow' }
}
Say ''
Say 'Будет сделано: все старые алерты IB Setups в аккаунте удаляются, на каждый график выше создаётся новый.' 'Cyan'
Say 'Алерт запоминает настройки индикатора в момент создания. Если BIAS ещё не выставлен — выставьте его и запустите инструмент снова.'
if (-not (Ask 'Продолжить?')) { Stop-Tool 'Отменено.' }

# ---------- tab switching ----------
# The tab bar shows the symbol of each tab's ACTIVE pane. Several tabs can show the same symbol,
# and a background tab is not rendered (its elements have zero size), so after each click we wait
# until the wanted page really draws its toolbar.
$RENDERED = "(() => { const b = document.querySelector('[data-name=alerts]') || document.querySelector('[data-name=header-toolbar-symbol-search]'); return JSON.stringify({ok: !!b && b.getBoundingClientRect().width > 0, vis: document.visibilityState}); })()"

function Test-Rendered($target) {
    $ws = Open-Cdp $target
    try { return [bool](Js $ws $RENDERED).ok } finally { Close-Cdp $ws }
}

function Show-Target($target) {
    if (Test-Rendered $target) { return $true }
    $ws = Open-Cdp $target
    try { $label = ((Js $ws "window.TradingViewApi.activeChart().symbol()") -split ':')[-1] } finally { Close-Cdp $ws }
    $code = "(() => JSON.stringify([...document.querySelectorAll('span')].filter(e => e.childElementCount === 0 && e.textContent.trim() === $(J $label) && e.getBoundingClientRect().y < 40 && e.getBoundingClientRect().width > 0).map(e => { const r = e.getBoundingClientRect(); return {x: r.x + r.width/2, y: r.y + r.height/2}; })))()"
    foreach ($t in (Get-Targets | Where-Object { $_.type -eq 'page' -and $_.url -like 'file:///*' })) {
        $ws = Open-Cdp $t
        try {
            foreach ($pt in @(Js $ws $code)) {
                if ($null -eq $pt.x) { continue }
                Click $ws $pt
                for ($k = 0; $k -lt 12; $k++) { Start-Sleep -Milliseconds 500; if (Test-Rendered $target) { Start-Sleep -Milliseconds 800; return $true } }
            }
        } finally { Close-Cdp $ws }
    }
    return $false
}

# Screenshot of a chart page for troubleshooting, saved next to the script in «debug»
function Save-Shot($ws, [string]$name) {
    try {
        $dir = Join-Path $PSScriptRoot 'debug'
        if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
        $f = Join-Path $dir (($name -replace '[^\w.-]', '_') + '.png')
        $r = Send-Cdp $ws 'Page.captureScreenshot' @{ format = 'png' }
        [IO.File]::WriteAllBytes($f, [Convert]::FromBase64String($r.result.data))
        Say "     снимок экрана: $f" 'DarkGray'
    } catch { Say "     снимок не сохранился: $($_.Exception.Message)" 'DarkGray' }
}

# the tab that is on screen now - shown again at the end in -Auto
$origTarget = $null
if ($Auto) { foreach ($t in (Get-Targets | Where-Object { $_.type -eq 'page' -and $_.url -match '/chart/' })) { if (Test-Rendered $t) { $origTarget = $t; break } } }

# ---------- 3. Delete old IB Setups alerts ----------
$ROWS = "[...document.querySelectorAll('div')].filter(e => { const r = e.getBoundingClientRect(); return r.width > 150 && r.height > 40 && r.height < 90 && /^IB Setups/.test(e.textContent.trim()) && e.textContent.includes('alert()') && ![...e.children].some(k => /^IB Setups/.test(k.textContent.trim()) && k.getBoundingClientRect().height > 40); })"
# -Symbols: delete only the alerts of these charts (the alert row carries the ticker)
if ($SymList.Count -gt 0) { $ROWS = "$ROWS.filter(e => $(J @($charts | ForEach-Object { $_.short })).some(t => e.textContent.includes(t)))" }
$first = $charts[0]
Show-Target $first.target | Out-Null
$ws = Open-Cdp $first.target
try {
    if (-not (Pt $ws "document.querySelector('[data-name=set-alert-button]')")) {
        $b = Pt $ws "document.querySelector('[data-name=alerts]')"
        if ($b) { Click $ws $b; Start-Sleep 2 }
    }
    $tab = Pt $ws (ByText $L.alertsTab '[role=tab]')
    if ($tab) { Click $ws $tab; Start-Sleep 2 }
    $before = [int](Js $ws "JSON.stringify($ROWS.length)")
    for ($i = 0; $i -lt 40; $i++) {
        $row = Pt $ws "$ROWS[0]"
        if (-not $row) { break }
        Click $ws $row 'right'; Start-Sleep -Milliseconds 1200
        $del = Pt $ws (ByText $L.delete)
        if (-not $del) { Send-Cdp $ws 'Input.dispatchKeyEvent' @{ type = 'keyDown'; key = 'Escape'; code = 'Escape'; windowsVirtualKeyCode = 27 } | Out-Null; Say '  не нашёл пункт «Удалить» в меню алерта, пропускаю удаление' 'Yellow'; break }
        Click $ws $del; Start-Sleep -Milliseconds 1500
        $ok = Pt $ws (ByText $L.delete 'button')
        if ($ok) { Click $ws $ok; Start-Sleep -Milliseconds 1500 }
    }
    $after = [int](Js $ws "JSON.stringify($ROWS.length)")
    Say "Старых алертов удалено: $($before - $after)"
} finally { Close-Cdp $ws }

# ---------- 4. One alert per chart ----------
# The alert dialog is found through its «Отмена / Cancel» button: the nearest ancestor that also holds «Создать / Create».
$CANCEL = @('Отмена', 'Cancel', 'Скасувати')
$ROOT = "(() => { const bs = [...document.querySelectorAll('button')].filter(b => b.getBoundingClientRect().width > 0); const c = bs.find(b => $(J $CANCEL).includes(b.textContent.trim())); if (!c) return null; let d = c; while (d.parentElement && !(d.getBoundingClientRect().height > 150 && [...d.querySelectorAll('button')].some(b => $(J $L.create).includes(b.textContent.trim())))) d = d.parentElement; return d; })()"
$DLG = "(() => { const d = $ROOT; return JSON.stringify({open: !!d, text: d ? d.innerText.slice(0, 3000) : '', w: innerWidth, h: innerHeight, vis: document.visibilityState}); })()"
function Wait-Dialog($ws, [string]$need) {
    $d = $null
    for ($k = 0; $k -lt 16; $k++) {
        Start-Sleep -Milliseconds 500
        $d = Js $ws $DLG
        if ($d.open -and $d.text.Contains($need)) { return $d }
    }
    return $d
}
function Esc($ws) { Send-Cdp $ws 'Input.dispatchKeyEvent' @{ type = 'keyDown'; key = 'Escape'; code = 'Escape'; windowsVirtualKeyCode = 27 } | Out-Null }

$made = 0
foreach ($c in $charts) {
    if (-not (Show-Target $c.target)) { Say "  $($c.short): не получилось открыть его вкладку" 'Red'; continue }
    $ws = Open-Cdp $c.target
    try {
        $act = Js $ws "(() => { const a = window.TradingViewApi; a.setActiveChart($($c.pane)); return a.activeChart().symbol(); })()"
        Start-Sleep -Milliseconds 1500
        if ($act -ne $c.symbol) { Say "  $($c.short): не удалось сделать окно графика активным ($act)" 'Red'; continue }
        # The toolbar can hold several «Создать оповещение» buttons (a compact one and a hidden full one):
        # take the one that is really on screen and on top at its centre.
        $b = Pt $ws "[...document.querySelectorAll('[aria-label]')].find(e => { if (!$(J $L.createAlert).includes(e.getAttribute('aria-label'))) return false; const r = e.getBoundingClientRect(); if (r.width === 0 || r.y > 60 || r.x < 0 || r.x + r.width > innerWidth) return false; const t = document.elementFromPoint(r.x + r.width/2, r.y + r.height/2); return !!t && (t === e || e.contains(t)); })"
        if ($b) {
            Click $ws $b
            $d = Wait-Dialog $ws $c.short
        } else {
            Say "  $($c.short): кнопка «Создать оповещение» не видна на верхней панели, пробую Alt+A" 'Yellow'
            $d = @{ open = $false }
        }
        if (-not ($d.open -and $d.text.Contains($c.short))) {
            # fallback 1: the «+» button of the alerts panel on the right
            Esc $ws
            if (-not (Pt $ws "document.querySelector('[data-name=set-alert-button]')")) {
                $p = Pt $ws "document.querySelector('[data-name=alerts]')"
                if ($p) { Click $ws $p; Start-Sleep 2 }
            }
            $plus = Pt $ws "document.querySelector('[data-name=set-alert-button]')"
            if ($plus) { Say "  $($c.short): пробую кнопку «+» в панели алертов" 'Yellow'; Click $ws $plus; $d = Wait-Dialog $ws $c.short }
        }
        if (-not ($d.open -and $d.text.Contains($c.short))) {
            # fallback 2: TradingView hotkey Alt+A opens the alert dialog for the active chart
            Say "  $($c.short): пробую Alt+A" 'Yellow'
            Esc $ws
            Send-Cdp $ws 'Input.dispatchKeyEvent' @{ type = 'keyDown'; modifiers = 1; key = 'a'; code = 'KeyA'; windowsVirtualKeyCode = 65 } | Out-Null
            Send-Cdp $ws 'Input.dispatchKeyEvent' @{ type = 'keyUp'; modifiers = 1; key = 'a'; code = 'KeyA'; windowsVirtualKeyCode = 65 } | Out-Null
            $d = Wait-Dialog $ws $c.short
        }
        if (-not ($d.open -and $d.text.Contains($c.short))) {
            Say "  $($c.short): окно алерта не открылось или открылось для другого тикера (окно $($d.w)x$($d.h), $($d.vis))" 'Red'
            $flat = ($d.text -replace '\s+', ' ')
            if ($flat) { Say ('     в окне: ' + $flat.Substring(0, [Math]::Min(160, $flat.Length))) 'DarkGray' }
            Save-Shot $ws "$($c.short)-dialog"; Esc $ws; continue
        }
        $cond = Pt $ws "(() => { const d = $ROOT; return d && [...d.querySelectorAll('span, div, button')].find(e => (e.childElementCount === 0 || e.tagName === 'BUTTON') && $(J $L.price).includes(e.textContent.trim()) && e.getBoundingClientRect().width > 0); })()"
        if (-not $cond) { Say "  $($c.short): не нашёл список условий" 'Red'; Save-Shot $ws "$($c.short)-condition"; Esc $ws; continue }
        Click $ws $cond; Start-Sleep -Milliseconds 1500
        $opt = Pt $ws "[...document.querySelectorAll('[role=option]')].find(e => e.getBoundingClientRect().width > 0 && e.textContent.trim().startsWith('IB Setups'))"
        if (-not $opt) { Say "  $($c.short): индикатора нет в списке условий" 'Red'; Save-Shot $ws "$($c.short)-options"; Esc $ws; Esc $ws; continue }
        Click $ws $opt
        $d = Wait-Dialog $ws 'alert()'
        if (-not $d.text.Contains('alert()')) { Say "  $($c.short): условие не «alert()», окно оставлено открытым" 'Red'; Save-Shot $ws "$($c.short)-alert"; continue }
        $cr = Pt $ws "(() => { const d = $ROOT; return d && [...d.querySelectorAll('button')].find(b => $(J $L.create).includes(b.textContent.trim()) && b.getBoundingClientRect().width > 0); })()"
        Click $ws $cr; Start-Sleep 3
        $made++
        Say "  $($c.short): алерт создан" 'Green'
    } finally { Close-Cdp $ws }
}

# ---------- 5. Check ----------
Show-Target $charts[0].target | Out-Null
$ws = Open-Cdp $charts[0].target
try { $n = Js $ws "JSON.stringify($ROWS.length)" } finally { Close-Cdp $ws }
Say ''
Say "Готово: создано $made из $($charts.Count). Алертов IB Setups в списке: $n." 'Cyan'
Say 'Уведомления придут туда, что отмечено в настройках алерта: приложение TradingView на телефоне, всплывающее окно, почта, звук.'
Say 'После смены BIAS запустите инструмент снова.'
if ($Auto) {
    if ($origTarget) { Show-Target $origTarget | Out-Null }
    try { Stop-Transcript | Out-Null } catch {}
    Write-Output ("RESULT made=$made of=$($charts.Count) list=$n")
    if ($made -eq $charts.Count) { exit 0 } else { exit 4 }
}

if (-not $KeepPort) {
    Say ''
    if (Ask 'Перезапустить TradingView в обычном режиме, без порта управления? Рекомендуется') {
        Get-Process TradingView -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | ForEach-Object { $_.CloseMainWindow() | Out-Null }
        for ($i = 0; $i -lt 30 -and @(Get-Process TradingView -ErrorAction SilentlyContinue).Count -gt 0; $i++) { Start-Sleep 1 }
        $exe = Find-TvExe
        if ($exe) { Start-Process -FilePath $exe -RedirectStandardOutput "$env:TEMP\tradingview-out.log" -RedirectStandardError "$env:TEMP\tradingview-err.log" }
    }
}
try { Stop-Transcript | Out-Null } catch {}
if (-not $Yes) { Read-Host 'Нажмите Enter, чтобы закрыть' | Out-Null }
