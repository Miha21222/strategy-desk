# One check of rust-e2e-windows.yml: runs the block, prints PASS / FAIL / SKIPPED
# and appends a row to $env:E2E_DIR\results.tsv. It never fails the step itself,
# so every later check still runs; the «summary» step fails the job on any FAIL.
#
#   & .github/e2e/step.ps1 -Name keyring -Block { cargo test ... }
#
# The block FAILS when it throws or when the last native command exits non-zero.
# It is SKIPPED when it throws a message starting with «SKIP:» (the reason follows).
param(
  [Parameter(Mandatory)] [string] $Name,
  [Parameter(Mandatory)] [scriptblock] $Block
)

$dir = $env:E2E_DIR
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$log = Join-Path $dir "step-$Name.log"
$t0 = [DateTime]::UtcNow  # not local: a step may change the zone
$status = 'PASS'
$note = ''
try {
  $global:LASTEXITCODE = 0
  & $Block 2>&1 | Tee-Object -FilePath $log
  if ($LASTEXITCODE -ne 0) {
    $status = 'FAIL'
    $note = "exit $LASTEXITCODE"
  }
} catch {
  $msg = "$($_.Exception.Message)"
  if ($msg.StartsWith('SKIP:')) {
    $status = 'SKIPPED'
    $note = $msg.Substring(5).Trim()
  } else {
    $status = 'FAIL'
    $note = $msg
  }
  "$status ${Name}: $msg" | Out-File -Append -FilePath $log
}
$secs = [int]([DateTime]::UtcNow - $t0).TotalSeconds
if ($status -eq 'PASS' -and (Test-Path $log)) {
  # The block's own one-line verdict (a «PASS …» line of the Rust test), if any.
  $own = Select-String -Path $log -Pattern '^PASS ' | Select-Object -Last 1
  if ($own) { $note = $own.Line.Substring(5) }
}
$note = ($note -replace "[\t\r\n]+", ' ')
if ($note.Length -gt 300) { $note = $note.Substring(0, 300) + '…' }
"$Name`t$status`t$secs`t$note" | Out-File -Append -Encoding utf8 -FilePath (Join-Path $dir 'results.tsv')
Write-Host "==== $status $Name (${secs}s) $note"
exit 0
