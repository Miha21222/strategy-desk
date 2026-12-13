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
function Problem([string]$s) { $problems.Add($s); Say "  ПРОБЛЕМА: $s" }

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

Head "2. Задачи Планировщика Windows"
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object { $_.TaskName -like 'Strategy Desk *' -or $_.TaskName -like 'Trading *' -or $_.TaskName -like 'DTP*' })
if ($tasks.Count -eq 0) { Problem "задач «Strategy Desk …» нет: расписание не зарегистрировано (Настройки, блок «Расписание»)" }
$want = @('Strategy Desk EU 0930', 'Strategy Desk US 1500', 'Strategy Desk US 1600', 'Strategy Desk Review 2000')
foreach ($w in $want) { if (-not ($tasks | Where-Object TaskName -eq $w)) { Problem "нет задачи «$w»" } }
foreach ($t in ($tasks | Sort-Object TaskName)) {
    $i = $t | Get-ScheduledTaskInfo -ErrorAction SilentlyContinue
    $a = $t.Actions | Select-Object -First 1
    $trig = ($t.Triggers | ForEach-Object { if ($_.StartBoundary) { ([datetime]$_.StartBoundary).ToString('HH:mm') } }) -join ', '
    $days = ($t.Triggers | ForEach-Object { $_.DaysOfWeek }) -join ','
    Say ("  {0}" -f $t.TaskName)
    Say ("     состояние: {0}   время: {1}   дни (маска): {2}   будит компьютер: {3}" -f $t.State, $trig, $days, $t.Settings.WakeToRun)
    Say ("     запуск при пропуске: {0}   только от сети: {1}   лимит: {2}" -f $t.Settings.StartWhenAvailable, $t.Settings.DisallowStartIfOnBatteries, $t.Settings.ExecutionTimeLimit)
    if ($i) {
        $code = '0x{0:X}' -f $i.LastTaskResult
        Say ("     последний запуск: {0}   код: {1}   следующий: {2}   пропущено: {3}" -f $i.LastRunTime, $code, $i.NextRunTime, $i.NumberOfMissedRuns)
        if ($t.TaskName -like 'Strategy Desk *' -and $i.LastTaskResult -ne 0 -and $i.LastTaskResult -ne 267011 -and $i.LastTaskResult -ne 267009) { Problem "«$($t.TaskName)»: последний код $code" }
    }
    Say ("     команда: {0} {1}" -f $a.Execute, $a.Arguments)
    if ($t.TaskName -like 'Strategy Desk *') {
        $p = ($a.Execute -replace '"', '')
        if ($p -and -not (Test-Path $p)) { Problem "«$($t.TaskName)» указывает на файл, которого нет: $p" }
        if ($t.State -eq 'Disabled') { Problem "«$($t.TaskName)» выключена" }
    }
    if ($t.TaskName -like 'Trading *' -or $t.TaskName -like 'DTP*') { Problem "осталась старая задача «$($t.TaskName)»: возможен двойной запуск" }
}

Head "3. Пробуждение компьютера"
try {
    $wt = (powercfg /query SCHEME_CURRENT SUB_SLEEP RTCWAKE) 2>$null | Select-String 'Current (AC|DC) Power Setting Index|Текущее значение'
    foreach ($l in $wt) { Say ("  {0}" -f $l.Line.Trim()) }
    Say "  (0 = таймеры пробуждения выключены, 1 = включены, 2 = только важные)"
    $timers = (powercfg /waketimers) 2>$null
    Say "  активные таймеры пробуждения:"
    foreach ($l in $timers) { if ($l.Trim()) { Say ("     {0}" -f $l.Trim()) } }
} catch { Say "  powercfg недоступен: $($_.Exception.Message)" }

Head "4. Журналы запусков за $Days дн."
$logs = Join-Path $data 'logs'
$since = (Get-Date).Date.AddDays(-$Days)
$runLogs = @()
if (Test-Path $logs) {
    $runLogs = @(Get-ChildItem $logs -Filter 'run-*.log' -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -ge $since } | Sort-Object LastWriteTime)
    if ($runLogs.Count -eq 0) { Problem "за $Days дн. нет ни одного журнала run-*.log: задачи не запускались или не дошли до Desk" }
    foreach ($f in $runLogs) {
        $lines = @(Get-Content $f.FullName -Encoding UTF8 -ErrorAction SilentlyContinue)
        $last = ($lines | Select-Object -Last 3) -join ' | '
        Say ("  {0}   {1}   {2} строк" -f $f.Name, $f.LastWriteTime.ToString('dd.MM HH:mm'), $lines.Count)
        Say ("     конец: {0}" -f $last)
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
        foreach ($pair in @(@('Европа', "scale_${k}_eu.json"), @('США', "scale_${k}_us.json"), @('итог', "review_${k}.json"))) {
            $f = Join-Path $state $pair[1]
            if (Test-Path $f) { $have += ("{0} {1}" -f $pair[0], (Get-Item $f).LastWriteTime.ToString('HH:mm')) } else { $have += ("{0} НЕТ" -f $pair[0]) }
        }
        $ott = @(Get-ChildItem $state -Filter "ott_${k}_*.json" -ErrorAction SilentlyContinue | ForEach-Object { $_.BaseName -replace "ott_${k}_", '' })
        Say ("  {0} {1}: {2}; траектория: {3}" -f $k, $day.ToString('ddd'), ($have -join ', '), ($(if ($ott.Count) { $ott -join ' ' } else { 'НЕТ' })))
    }
    Say "  (время показывает, когда файл записан в последний раз; «НЕТ» в прошедший будний день значит, что запуск не дал результата)"
} else { Say "  папка проекта не найдена, этот шаг пропущен" }

Head "6. Журнал Планировщика (последние события задач Desk)"
try {
    $ev = Get-WinEvent -LogName 'Microsoft-Windows-TaskScheduler/Operational' -MaxEvents 4000 -ErrorAction Stop |
        Where-Object { $_.TimeCreated -ge $since -and $_.Message -like '*Strategy Desk*' -and $_.Id -in 100, 101, 102, 103, 111, 129, 201, 202, 203, 322, 329 } |
        Sort-Object TimeCreated | Select-Object -Last 60
    foreach ($e in $ev) { Say ("  {0}  id {1}  {2}" -f $e.TimeCreated.ToString('dd.MM HH:mm:ss'), $e.Id, (($e.Message -split "`n")[0]).Trim()) }
    if (-not $ev) { Say "  событий нет (журнал Планировщика может быть выключен: это не ошибка)" }
} catch { Say "  журнал Планировщика недоступен или выключен: $($_.Exception.Message)" }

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
    Write-Host "Пришлите оба файла. Секретов в них нет: Desk не пишет сессию TradingView ни в настройки, ни в журналы."
} catch { Write-Host "Архив журналов собрать не удалось: $($_.Exception.Message). Пришлите отчёт $report и папку $logs" }
