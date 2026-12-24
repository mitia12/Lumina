param(
  [string] $ToolchainRoot,
  [string] $FfmpegDirectory = (Join-Path $PSScriptRoot 'vendor\ffmpeg-static'),
  [switch] $Offline
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$media = (Resolve-Path -LiteralPath $FfmpegDirectory).Path
$target = Join-Path $root 'target'
$dist = Join-Path $root 'dist'
$env:CARGO_TARGET_DIR = $target
if ($ToolchainRoot) {
  $tools = (Resolve-Path -LiteralPath $ToolchainRoot).Path
  $env:Path = "$tools\rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;$env:Path"
  $env:CARGO_HOME = Join-Path $target 'cargo-home'
  $registry = Join-Path $env:CARGO_HOME 'registry'
  New-Item -ItemType Directory -Force $registry | Out-Null
  foreach ($kind in @('index','cache')) {
    if (!(Test-Path -LiteralPath "$registry\$kind")) {
      Copy-Item -LiteralPath "$tools\cargo\registry\$kind" -Destination $registry -Recurse
    }
  }
}
if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
Push-Location (Join-Path $root 'src-tauri')
try {
  cargo test --release --locked --bin lumina
  if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
  cargo build --release --locked
  if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
  New-Item -ItemType Directory -Force $dist | Out-Null
  Copy-Item -LiteralPath "$target\release\lumina.exe" -Destination "$dist\Lumina.exe"
  foreach ($name in @('ffmpeg.exe','ffmpeg.exe.LICENSE','ffmpeg.exe.README')) {
    Copy-Item -LiteralPath (Join-Path $media $name) -Destination $dist
  }
  Write-Output "$dist\Lumina.exe"
} finally { Pop-Location }

