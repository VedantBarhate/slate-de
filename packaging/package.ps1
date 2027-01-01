# Builds Slate in release mode and assembles a standalone Windows x64 bundle
# under dist/slate-win64/.

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Dist = Join-Path $Root "dist\slate-win64"

Write-Host "Building slate-app (release)..."
cargo build --release -p slate-app
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (Test-Path $Dist) {
    Remove-Item -Recurse -Force $Dist
}
New-Item -ItemType Directory -Path $Dist | Out-Null
New-Item -ItemType Directory -Path (Join-Path $Dist "config") | Out-Null
New-Item -ItemType Directory -Path (Join-Path $Dist "assets") | Out-Null

Copy-Item (Join-Path $Root "target\release\slate-app.exe") (Join-Path $Dist "slate-app.exe")
Copy-Item (Join-Path $Root "config\defaults.toml") (Join-Path $Dist "config\defaults.toml")
Copy-Item -Recurse (Join-Path $Root "assets\*") (Join-Path $Dist "assets")
Copy-Item (Join-Path $Root "README.md") (Join-Path $Dist "README.md")

Write-Host "Packaged standalone Slate bundle at: $Dist"
Get-ChildItem $Dist
