# check-schedule.ps1: read-only check of the Strategy Desk schedule on this PC.
# It changes nothing: no task, no setting, no file of the app. It writes one report
# and one zip with copies of the last logs to the Desktop.
# Run:  powershell -ExecutionPolicy Bypass -File .\check-schedule.ps1 [-Days 5]
param([int]$Days = 5)

$ErrorActionPreference = 'Continue'
$stamp = Get-Date -Format 'yyyy-MM-dd_HHmm'
$desk = [Environment]::GetFolderPath('Desktop')
$report = Join-Path $desk "desk-schedule-check_$stamp.txt"
$zip = Join-Path $desk "desk-schedule-logs_$stamp.zip"
$data = Join-Path $env:APPDATA 'strategy-desk-rs'
$out = New-Object System.Collections.Generic.List[string]
$problems = New-Object System.Collections.Generic.List[string]
function Say([string]$s = '') { $out.Add($s); Write-Host $s }
function Head([string]$s) { Say ''; Say "=== $s ===" }
$held = New-Object System.Collections.Generic.List[string]
$hold = $false
# Inside a block ($hold) a problem is printed after the block's own lines (Flush), not between them.
function Problem([string]$s) { $problems.Add($s); if ($script:hold) { $held.Add($s) } else { Say "  ПРОБЛЕМА: $s" } }
function Flush { foreach ($h in $held) { Say "     ПРОБЛЕМА: $h" }; $held.Clear(); $script:hold = $false }

Say "Проверка расписания Strategy Desk"
Say "Компьютер: $env:COMPUTERNAME   пользователь: $env:USERNAME"
Say ("Время: {0}   часовой пояс: {1}" -f (Get-Date -Format 'dd.MM.yyyy HH:mm:ss'), (Get-TimeZone).Id)
if ((Get-TimeZone).BaseUtcOffset.TotalHours -ne 2) { Problem "часовой пояс не киевский (UTC+2): задачи стоят по местному времени" }

Head "1. Приложение"
$exe = Join-Path $env:LOCALAPPDATA 'Programs\Strategy Desk RS\strategy-desk.exe'
if (Test-Path $exe) {
    $fi = Get-Item $exe
    Say ("  exe: {0}" -f $exe)
    Say ("  версия: {0}   собран: {1}" -f $fi.VersionInfo.ProductVersion, $fi.LastWriteTime.ToString('dd.MM.yyyy HH:mm'))
} else { Problem "нет файла $exe" }
$settingsFile = Join-Path $data 'settings.json'
$vault = $null
if (Test-Path $settingsFile) {
    try {
        $s = Get-Content $settingsFile -Raw -Encoding UTF8 | ConvertFrom-Json
        $vault = $s.vault
        Say ("  папка проекта: {0}" -f $vault)
        Say ("  расписание в настройках: включено={0} Европа={1} США={2} итог={3} план скилла={4}" -f $s.schedule.enabled, $s.schedule.eu, $s.schedule.us, $s.schedule.review, $s.schedule.plan)
        Say ("  порт графика: {0}   сервер TradingView: {1}" -f $s.cdp_port, $s.macro_mcp)
        if (-not $s.schedule.enabled) { Problem "расписание выключено в настройках Desk" }
        if ($vault -and -not (Test-Path $vault)) { Problem "папки проекта нет на диске" }
    } catch { Problem "settings.json не читается: $($_.Exception.Message)" }
} else { Problem "нет файла настроек $settingsFile" }
$skillVer = Join-Path $env:USERPROFILE '.tvmcp\skill_restore\daily-trading-plan\SD-VERSION'
if (Test-Path $skillVer) { Say ("  скилл плана в рабочей папке: {0}" -f (Get-Content $skillVer -Raw).Trim()) }
else { Say "  скилл плана в рабочей папке: файла SD-VERSION нет (появится после первого запуска плана)" }
Say "  (рабочая папка скилла обновляется до версии из приложения при следующем запуске плана)"

Head "2. Задачи Планировщика Windows"
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object { $_.TaskName -like 'Strategy Desk *' -or $_.TaskName -like 'Trading *' -or $_.TaskName -like 'DTP*' })
if ($tasks.Count -eq 0) { Problem "задач «Strategy Desk …» нет: расписание не зарегистрировано (Настройки, блок «Расписание»)" }
$want = @('Strategy Desk EU 0900', 'Strategy Desk US 1440', 'Strategy Desk US 1540', 'Strategy Desk Review 2000')
foreach ($w in $want) { if (-not ($tasks | Where-Object TaskName -eq $w)) { Problem "нет задачи «$w»" } }
foreach ($t in ($tasks | Sort-Object TaskName)) {
    $i = $t | Get-ScheduledTaskInfo -ErrorAction SilentlyContinue
    $a = $t.Actions | Select-Object -First 1
    $trig = ($t.Triggers | ForEach-Object { if ($_.StartBoundary) { ([datetime]$_.StartBoundary).ToString('HH:mm') } }) -join ', '
    $mask = ($t.Triggers | Select-Object -First 1).DaysOfWeek
    $dow = if ($mask -eq 62) { 'Пн–Пт' } elseif ($mask -eq 127) { 'каждый день' } elseif ($null -eq $mask) { 'не по дням недели' } else { "маска $mask" }
    Say ("  {0}" -f $t.TaskName)
    $hold = $true
    Say ("     состояние: {0}   время: {1}   дни: {2}   будит компьютер: {3}" -f $t.State, $trig, $dow, $t.Settings.WakeToRun)
    Say ("     запуск при пропуске: {0}   только от сети: {1}   лимит: {2}" -f $t.Settings.StartWhenAvailable, $t.Settings.DisallowStartIfOnBatteries, $t.Settings.ExecutionTimeLimit)
    if ($i) {
        $code = '0x{0:X}' -f $i.LastTaskResult
        Say ("     последний запуск: {0}   код: {1}   следующий: {2}   пропущено: {3}" -f $i.LastRunTime, $code, $i.NextRunTime, $i.NumberOfMissedRuns)
        # A start well after the trigger means the PC was asleep or off at that minute.
        $first = $t.Triggers | Select-Object -First 1
        if ($t.TaskName -like 'Strategy Desk *' -and $first.StartBoundary -and $i.LastRunTime -and $i.LastRunTime.Year -gt 2000) {
            $planned = $i.LastRunTime.Date + ([datetime]$first.StartBoundary).TimeOfDay
            $late = [int]($i.LastRunTime - $planned).TotalMinutes
            if ($late -lt 0) { $late += 1440 }
            if ($late -gt 10) { Problem ("«{0}»: последний запуск {1} опоздал на {2} мин от времени задачи (компьютер спал или был выключен)" -f $t.TaskName, $i.LastRunTime.ToString('dd.MM HH:mm'), $late) }
        }
        if ($t.TaskName -like 'Strategy Desk *' -and $i.LastTaskResult -ne 0 -and $i.LastTaskResult -ne 267011 -and $i.LastTaskResult -ne 267009) { Problem "«$($t.TaskName)»: последний код $code" }
    }
    Say ("     команда: {0} {1}" -f $a.Execute, $a.Arguments)
    if ($t.TaskName -like 'Strategy Desk *') {
        $p = ($a.Execute -replace '"', '')
        if ($p -and -not (Test-Path $p)) { Problem "«$($t.TaskName)» указывает на файл, которого нет: $p" }
        if ($t.State -eq 'Disabled') { Problem "«$($t.TaskName)» выключена" }
    }
    if ($t.TaskName -like 'Trading *' -or $t.TaskName -like 'DTP*') { Problem "осталась старая задача «$($t.TaskName)»: возможен двойной запуск" }
    Flush
}

Head "3. Пробуждение компьютера"
try {
    $q = @(powercfg /query SCHEME_CURRENT SUB_SLEEP RTCWAKE 2>&1)
    $idx = @($q | Where-Object { "$_" -match '0x0000000[0-9a-fA-F]\s*$' } | Select-Object -Last 2)
    if ($idx.Count -eq 2) {
        Say ("  таймеры пробуждения, от сети:    {0}" -f ("$($idx[0])" -replace '^.*:\s*', ''))
        Say ("  таймеры пробуждения, от батареи: {0}" -f ("$($idx[1])" -replace '^.*:\s*', ''))
        Say "  (0x0 = выключены, 0x1 = включены, 0x2 = только важные)"
        if ("$($idx[0])" -match '0x00000000\s*$') { Problem "таймеры пробуждения от сети выключены: задачи обзоров и плана не разбудят компьютер" }
    } else { Say "  настройку таймеров пробуждения прочитать не удалось" }
    $timers = @(powercfg /waketimers 2>&1)
    Say "  активные таймеры пробуждения (нужны права администратора, без них будет отказ):"
    foreach ($l in $timers) { if ("$l".Trim()) { Say ("     {0}" -f "$l".Trim()) } }
} catch { Say "  powercfg недоступен: $($_.Exception.Message)" }

Head "4. Журналы запусков за $Days дн."
$logs = Join-Path $data 'logs'
$since = (Get-Date).Date.AddDays(-$Days)
$runLogs = @()
if (Test-Path $logs) {
    $runLogs = @(Get-ChildItem $logs -Filter 'run-*.log' -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $since } | Sort-Object LastWriteTime)
    if ($runLogs.Count -eq 0) { Problem "за $Days дн. нет ни одного журнала run-*.log: задачи не запускались или не дошли до Desk" }
    foreach ($f in ($runLogs | Sort-Object Name)) {
        $lines = @(Get-Content $f.FullName -Encoding UTF8 -ErrorAction SilentlyContinue)
        # One file collects every start of the day: a start that had nothing to do is normal next to one that worked
        # (US has two triggers, 14:40 and 15:40; a second plan run gives way to the first). It is a problem only
        # when no start of the day reached "exit code: 0".
        $done = @($lines | Where-Object { $_ -match 'exit code:?\s*0\b' }).Count
        $bad = @($lines | Where-Object { $_ -match 'exit code' -and $_ -notmatch 'exit code:?\s*0\b' })
        $idle = @($lines | Where-Object { $_ -match 'nothing to do' })
        $cost = ($lines | Where-Object { $_ -match '\[cost\]' } | Select-Object -Last 1)
        $tail = "успешных запусков: $done"
        if ($idle.Count) { $tail += "   без работы: $($idle.Count)" }
        if ($cost) { $tail += "   " + "$cost".Trim() }
        Say ("  {0}   записан {1}   строк: {2}   {3}" -f $f.Name, $f.LastWriteTime.ToString('dd.MM HH:mm'), $lines.Count, $tail)
        if ($bad.Count) { Problem ("{0}: {1}" -f $f.Name, "$($bad[-1])".Trim()) }
        if ($done -eq 0 -and $idle.Count) {
            $why = "$($idle[-1])".Trim()
            if ($why -match "not this window's minute") { Problem ("{0}: единственный запуск пришёлся не на минуту окна (компьютер проснулся поздно), обзор по расписанию не собран" -f $f.Name) }
            else { Problem ("{0}: ни один запуск не сделал работу: {1}" -f $f.Name, $why) }
        } elseif ($done -eq 0 -and -not $bad.Count) { Say "     (строки с кодом выхода нет: запуск мог ещё идти или был прерван)" }
    }
    foreach ($lock in @('run.lock', 'plan.lock', 'plan.wait.lock')) {
        $lf = Join-Path $logs $lock
        if (Test-Path $lf) { Say ("  замок {0} от {1}" -f $lock, (Get-Item $lf).LastWriteTime.ToString('dd.MM HH:mm')) }
    }
} else { Problem "нет папки журналов $logs" }

Head "5. Что появилось в папке проекта по дням"
if ($vault -and (Test-Path (Join-Path $vault 'indices-kb\state'))) {
    $state = Join-Path $vault 'indices-kb\state'
    for ($d = $Days; $d -ge 0; $d--) {
        $day = (Get-Date).Date.AddDays(-$d)
        if ($day.DayOfWeek -in 'Saturday', 'Sunday') { continue }
        $k = $day.ToString('yyyy-MM-dd')
        $have = @()
        $hold = $true
        foreach ($pair in @(@('Европа', "scale_${k}_eu.json"), @('США', "scale_${k}_us.json"), @('итог', "review_${k}.json"))) {
            $f = Join-Path $state $pair[1]
            if (Test-Path $f) { $have += ("{0} есть ({1})" -f $pair[0], (Get-Item $f).LastWriteTime.ToString('dd.MM HH:mm')) }
            else {
                $have += ("{0} НЕТ" -f $pair[0])
                $due = @{ 'Европа' = 10; 'США' = 17; 'итог' = 21 }[$pair[0]]
                if ($d -gt 0 -or (Get-Date).Hour -ge $due) { Problem ("{0}: нет файла «{1}»" -f $k, $pair[0]) }
            }
        }
        $ott = @(Get-ChildItem $state -Filter "ott_${k}_*.json" -ErrorAction SilentlyContinue | Where-Object { $_.Name -notlike '*.test.*' } | ForEach-Object { $_.BaseName -replace "ott_${k}_", '' })
        Say ("  {0} {1}: {2}; траектория: {3}" -f $k, $day.ToString('ddd'), ($have -join ', '), ($(if ($ott.Count) { $ott -join ' ' } else { 'НЕТ' })))
        Flush
    }
    Say "  (в скобках время последней записи файла: если обзор пересобирали позже, это время пересборки, а не запуска по расписанию)"
} else { Say "  папка проекта не найдена, этот шаг пропущен" }

Head "6. Журнал Планировщика (последние события задач Desk)"
try {
    $ev = Get-WinEvent -LogName 'Microsoft-Windows-TaskScheduler/Operational' -MaxEvents 4000 -ErrorAction Stop |
        Where-Object { $_.TimeCreated -ge $since -and $_.Message -like '*Strategy Desk*' -and $_.Id -in 100, 101, 102, 103, 111, 129, 201, 202, 203, 322, 329 } |
        Sort-Object TimeCreated | Select-Object -Last 60
    foreach ($e in $ev) { Say ("  {0}  id {1}  {2}" -f $e.TimeCreated.ToString('dd.MM HH:mm:ss'), $e.Id, (($e.Message -split "`n")[0]).Trim()) }
    if (-not $ev) { Say "  событий задач Desk за этот срок нет" }
} catch {
    Say "  Журнал Планировщика выключен или пуст (так бывает по умолчанию, это не ошибка)."
    Say "  Включить на будущее (PowerShell от администратора): wevtutil sl Microsoft-Windows-TaskScheduler/Operational /e:true"
}

Head "Итог"
if ($problems.Count -eq 0) { Say "  Проблем не найдено." }
else { Say ("  Найдено проблем: {0}" -f $problems.Count); foreach ($p in $problems) { Say "   - $p" } }

[IO.File]::WriteAllLines($report, $out, (New-Object Text.UTF8Encoding($true)))
try {
    $tmp = Join-Path $env:TEMP "desk-schedule-logs_$stamp"
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null
    foreach ($f in $runLogs) { Copy-Item $f.FullName $tmp }
    if (Test-Path $logs) {
        Get-ChildItem $logs -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -notlike 'run-*.log' -and $_.Extension -in '.log', '.jsonl', '.txt' -and $_.LastWriteTime -ge $since } | ForEach-Object { Copy-Item $_.FullName $tmp }
    }
    Copy-Item $report $tmp
    if (Test-Path $zip) { Remove-Item $zip }
    Compress-Archive -Path (Join-Path $tmp '*') -DestinationPath $zip
    Remove-Item $tmp -Recurse -Force
    Write-Host ""
    Write-Host "Отчёт:   $report"
    Write-Host "Журналы: $zip"
    Write-Host "Пришлите оба файла. Сессии TradingView и ключей в них нет. Есть имя компьютера и пользователя, путь к папке проекта и тексты планов из журналов."
} catch { Write-Host "Архив журналов собрать не удалось: $($_.Exception.Message). Пришлите отчёт $report и папку $logs" }
