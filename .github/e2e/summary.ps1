# The table of rust-e2e-windows.yml: results.tsv -> summary.md (artifact and
# job summary). Fails on any FAIL and on any expected check that never reported.
param([Parameter(Mandatory)] [string[]] $Expect)
$dir = $env:E2E_DIR
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$tsv = Join-Path $dir 'results.tsv'
$rows = @()
if (Test-Path $tsv) {
  $rows = Get-Content $tsv -Encoding utf8 | Where-Object { $_ } | ForEach-Object {
    $c = $_ -split "`t", 4
    [pscustomobject]@{ Name = $c[0]; Status = $c[1]; Secs = $c[2]; Note = $c[3] }
  }
}
foreach ($e in $Expect) {
  if (-not ($rows | Where-Object Name -eq $e)) {
    $rows += [pscustomobject]@{ Name = $e; Status = 'FAIL'; Secs = ''; Note = 'never ran (an earlier step broke the job)' }
  }
}
$run = "$env:GITHUB_SERVER_URL/$env:GITHUB_REPOSITORY/actions/runs/$env:GITHUB_RUN_ID"
$md = @(
  '# Strategy Desk — fresh Windows user (rust-e2e-windows)',
  '',
  "Run: $run · commit ``$env:GITHUB_SHA`` · $((Get-CimInstance Win32_OperatingSystem).Caption) · zone $((Get-TimeZone).Id)",
  '',
  '| Check | Result | s | Note |',
  '| --- | --- | --- | --- |'
)
$md += $rows | ForEach-Object { "| $($_.Name) | **$($_.Status)** | $($_.Secs) | $(($_.Note -replace '\|', '/')) |" }
$md += ''
$md += 'GUI numbers come from software OpenGL (Mesa llvmpipe) on a VM: they are NOT perf numbers.'
$text = $md -join "`n"
$text | Out-File -Encoding utf8 -FilePath (Join-Path $dir 'summary.md')
$text | Out-File -Encoding utf8 -Append -FilePath $env:GITHUB_STEP_SUMMARY
$text
$bad = @($rows | Where-Object Status -eq 'FAIL')
if ($bad.Count) { Write-Error "$($bad.Count) check(s) failed: $($bad.Name -join ', ')"; exit 1 }
