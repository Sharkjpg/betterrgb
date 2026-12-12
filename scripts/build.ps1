# Builds BetterRGB on Windows.
#
#   scripts\build.ps1            portable folder + .zip in dist\
#   scripts\build.ps1 -Bundle    also an NSIS installer via the Tauri bundler
#   scripts\build.ps1 -Test      run tests and validate every preset first
#
# Needs: Rust (stable, MSVC toolchain), Node 20+, WebView2 (ships with Windows 10/11).
param([switch]$Bundle, [switch]$Test)
$ErrorActionPreference = "Stop"
$Root = Resolve-Path "$PSScriptRoot\.."
Set-Location $Root
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$Root\target" }
$Version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$Triple = ((rustc -vV) | Where-Object { $_ -like "host:*" }).Split(" ")[1]

function Run($exe, [string[]]$argv) {
  & $exe @argv
  if ($LASTEXITCODE -ne 0) { throw "$exe $argv failed with exit code $LASTEXITCODE" }
}

if ($Test) {
  Write-Host "==> tests"
  Run cargo @("test", "--release")
  Run cargo @("run", "--release", "-q", "-p", "betterrgb-cli", "--", "validate-preset", "--all", "presets")
}

Write-Host "==> UI frontend"
Push-Location apps\betterrgb-ui
if (-not (Test-Path node_modules)) { Run npm @("ci", "--no-audit", "--no-fund") }
Run npm @("run", "build")
Pop-Location

Write-Host "==> daemon and CLI"
Run cargo @("build", "--release", "-p", "betterrgb-daemon", "-p", "betterrgb-cli")

Write-Host "==> UI shell"
Run cargo @("build", "--release", "-p", "betterrgb-ui", "--features", "custom-protocol")

$Out = "dist\betterrgb-$Version-$Triple"
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($b in "betterrgb-daemon", "betterrgb-ui", "betterrgb-cli") { Copy-Item "$TargetDir\release\$b.exe" $Out }
Copy-Item -Recurse presets "$Out\presets"
Copy-Item README.md, PRESET_AUTHORING.md $Out
Copy-Item scripts/restart-lighting.ps1 $Out
Compress-Archive -Force -Path $Out -DestinationPath "$Out.zip"
Write-Host "portable build: $Out.zip"

if ($Bundle) {
  Write-Host "==> installer (NSIS)"
  $Bin = "apps\betterrgb-ui\src-tauri\binaries"
  New-Item -ItemType Directory -Force $Bin | Out-Null
  Copy-Item "$TargetDir\release\betterrgb-daemon.exe" "$Bin\betterrgb-daemon-$Triple.exe"
  Copy-Item "$TargetDir\release\betterrgb-cli.exe" "$Bin\betterrgb-cli-$Triple.exe"
  Push-Location apps\betterrgb-ui
  Run npx @("tauri", "build", "--bundles", "nsis", "--config", "src-tauri\tauri.bundle.conf.json")
  Pop-Location
  Get-ChildItem -Recurse "$TargetDir\release\bundle\nsis\*.exe" | Copy-Item -Destination dist
  Get-ChildItem dist\*.exe
}
