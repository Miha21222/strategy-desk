# The GUI on the VM: software OpenGL (Mesa llvmpipe, app-local next to the exe),
# then `--demo --bench-data-ready` (JSON) and `--demo` + a screenshot of the desktop.
# NOT perf numbers: a VM with software GL measures the CPU rasterizer.
param(
  [Parameter(Mandatory)] [ValidateSet('mesa', 'bench', 'shot')] [string] $What,
  [Parameter(Mandatory)] [string] $Exe
)
$ErrorActionPreference = 'Stop'
$dir = $env:E2E_DIR
$exeDir = Split-Path -Parent $Exe

if ($What -eq 'mesa') {
  $ver = $env:MESA_VERSION
  $want = $env:MESA_SHA256
  if (-not $ver) {
    # Not pinned yet: name the newest release so it can be pinned (and fail below).
    $rel = Invoke-RestMethod -Uri 'https://api.github.com/repos/pal1000/mesa-dist-win/releases/latest' `
      -Headers @{ Authorization = "Bearer $env:GITHUB_TOKEN"; 'User-Agent' = 'strategy-desk-e2e' }
    $ver = $rel.tag_name
    "latest release: $ver; assets: $(($rel.assets | ForEach-Object name) -join ', ')"
  }
  $asset = "mesa3d-$ver-release-msvc.7z"
  $url = "https://github.com/pal1000/mesa-dist-win/releases/download/$ver/$asset"
  $file = Join-Path $env:RUNNER_TEMP $asset
  Invoke-WebRequest -Uri $url -OutFile $file
  $have = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLowerInvariant()
  Write-Host "mesa $asset sha256 $have"
  if (-not $want) { throw "MESA_SHA256 is not pinned; this download hashes to $have" }
  if ($have -ne $want.ToLowerInvariant()) { throw "sha256 mismatch: want $want, have $have" }
  $out = Join-Path $env:RUNNER_TEMP 'mesa'
  & 7z x -y "-o$out" $file | Out-Null
  if ($LASTEXITCODE) { throw "7z exit $LASTEXITCODE" }
  # App-local deployment: opengl32.dll beside the exe wins over System32's
  # (it is not a KnownDLL); the gallium driver it loads sits next to it.
  $dlls = Get-ChildItem (Join-Path $out 'x64') -Filter '*.dll' |
    Where-Object { $_.Name -in @('opengl32.dll', 'libgallium_wgl.dll', 'libglapi.dll', 'dxil.dll') }
  if (-not ($dlls.Name -contains 'opengl32.dll')) { throw "no x64/opengl32.dll in $asset" }
  $dlls | ForEach-Object { Copy-Item $_.FullName $exeDir -Force; "copied $($_.Name)" }
  "PASS mesa $ver llvmpipe next to $Exe ($($dlls.Count) dlls, sha256 pinned)"
  exit 0
}

$env:GALLIUM_DRIVER = 'llvmpipe'
if ($What -eq 'bench') {
  $out = Join-Path $dir 'gui-bench.json'
  $err = Join-Path $dir 'gui-bench.stderr.txt'
  $p = Start-Process -FilePath $Exe -ArgumentList '--demo', '--bench-data-ready' -PassThru -NoNewWindow `
    -RedirectStandardOutput $out -RedirectStandardError $err
  if (-not $p.WaitForExit(180000)) { $p.Kill(); throw 'no answer in 180 s' }
  Get-Content $err -ErrorAction SilentlyContinue | Select-Object -Last 20
  $json = Get-Content $out -Raw
  "stdout: $json"
  if ($p.ExitCode -ne 0) { throw "exit $($p.ExitCode)" }
  $j = ($json.Trim() -split "`n" | Select-Object -Last 1) | ConvertFrom-Json
  if ($null -eq $j.data_ready_ms) { throw "no data_ready_ms in $json" }
  "PASS gui-bench: first_frame_ms=$($j.first_frame_ms) data_ready_ms=$($j.data_ready_ms) private_mb=$($j.private_mb) (software GL on a VM: not perf numbers)"
  exit 0
}

# shot
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$err = Join-Path $dir 'gui-demo.stderr.txt'
$stdout = Join-Path $dir 'gui-demo.stdout.txt'
$p = Start-Process -FilePath $Exe -ArgumentList '--demo' -PassThru `
  -RedirectStandardError $err -RedirectStandardOutput $stdout
Start-Sleep -Seconds 8
$alive = -not $p.HasExited
$b = [System.Windows.Forms.SystemInformation]::VirtualScreen
"screen $($b.Width)x$($b.Height) at $($b.X),$($b.Y); desk alive: $alive"
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
$png = Join-Path $dir 'gui-demo-screenshot.png'
$bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
# A blank capture (no desktop for this session) is one colour.
$colors = New-Object 'System.Collections.Generic.HashSet[int]'
for ($x = 0; $x -lt $b.Width; $x += 16) {
  for ($y = 0; $y -lt $b.Height; $y += 16) { [void]$colors.Add($bmp.GetPixel($x, $y).ToArgb()) }
}
$g.Dispose(); $bmp.Dispose()
if ($alive) { Stop-Process -Id $p.Id -Force } else { "exit code $($p.ExitCode)" }
Get-Content $err -ErrorAction SilentlyContinue | Select-Object -Last 20
if (-not $alive) { throw 'strategy-desk --demo exited within 8 s' }
if ($colors.Count -lt 4) { throw "the screenshot is blank ($($colors.Count) colours)" }
"PASS gui-screenshot: $png ($($b.Width)x$($b.Height), $($colors.Count) sampled colours, window alive after 8 s)"
