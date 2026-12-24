param(
  [Parameter(Mandatory=$true)] [string] $Ffmpeg
)
$ErrorActionPreference='Stop'
$root = Split-Path $PSScriptRoot -Parent
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$env:CARGO_TARGET_DIR = $target
$ff = (Resolve-Path -LiteralPath $Ffmpeg).Path
$dir = Join-Path $target ('check-' + [guid]::NewGuid())
$env:LUMINA_SMOKE_DIR = $dir
$env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $dir 'profile'
$files = Join-Path $dir 'files'
New-Item -ItemType Directory -Force "$files\nested" | Out-Null
[IO.File]::WriteAllText("$files\note.md",'sample')
[IO.File]::WriteAllText("$files\nested\child.txt",'nested')
Copy-Item -LiteralPath "$root\ui\assets\icon.png" -Destination "$files\img%50.png"
Copy-Item -LiteralPath "$root\ui\assets\icon.png" -Destination "$dir\outside.png"
& $ff -loglevel error -f lavfi -i color=c=green:s=160x90:r=12 -t 5 -c:v libvpx "$files\movie.webm"
if ($LASTEXITCODE -ne 0) {throw 'WebM failed'}
& $ff -loglevel error -f lavfi -i sine=frequency=200 -i "$root\ui\assets\icon.png" -t 3 -map 0:a -map 1:v -c:a libmp3lame -c:v mjpeg -disposition:v attached_pic -id3v2_version 3 "$files\album.mp3"
if ($LASTEXITCODE -ne 0) {throw 'Audio failed'}
& $ff -loglevel error -f lavfi -i testsrc2=s=1280x720:r=25 -t 9 -pix_fmt yuv420p -c:v libx264 -preset ultrafast -threads 4 -crf 18 "$files\long.mp4"
if ($LASTEXITCODE -ne 0) {throw 'H.264 failed'}
Push-Location "$root\src-tauri"
try {
  cargo build --release --features smoke --locked
  if ($LASTEXITCODE -ne 0) {throw 'Build failed'}
  Copy-Item -LiteralPath "$target\release\lumina.exe" -Destination "$dir\Smoke.exe"
  Copy-Item -LiteralPath $ff -Destination "$dir\ffmpeg.exe"
  foreach ($pass in 1,2) {
    $result = "$dir\result.json"
    if (Test-Path -LiteralPath $result) {Move-Item -LiteralPath $result -Destination "$dir\previous.json"}
    $p = Start-Process -FilePath "$dir\Smoke.exe" -PassThru -WindowStyle Hidden
    if (!$p.WaitForExit(60000)) { $p.Kill(); throw 'Timeout' }
    $report = (Get-Content -LiteralPath $result -Raw | ConvertFrom-Json)
    if (!$report.ok) { throw (Get-Content -Raw -LiteralPath $result) }
    Write-Output $report.checks
  }
} finally { Pop-Location }

