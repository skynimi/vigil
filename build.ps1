param([switch]$RefreshAssets)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    if ($RefreshAssets -or !(Test-Path "runtime\yolo.onnx") -or (Get-FileHash "runtime\yolo.onnx").Hash -ne "05c7d0598f735fb9b74c0ac0074cf0142347448949209358a520cfd94ad73a54" -or !(Test-Path "runtime\ffmpeg.exe") -or !(Test-Path "runtime\onnxruntime.dll") -or !(Test-Path "runtime\DirectML.dll")) {
        & "$PSScriptRoot\setup.ps1"
    }
    cargo test --release --locked
    if ($LASTEXITCODE) {throw "Tests failed"}
    cargo build --release --locked
    if ($LASTEXITCODE) {throw "Build failed"}
    $meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    $exe = Join-Path $meta.target_directory "release\vigil.exe"
    Copy-Item -Force -LiteralPath $exe -Destination "$PSScriptRoot\Vigil.exe"
    Write-Host "Ready to run $PSScriptRoot\Vigil.exe"
} finally { Pop-Location }
