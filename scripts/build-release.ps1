$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

Write-Host "[1/4] Building Control Center frontend..." -ForegroundColor Cyan
npm --prefix apps/control-center run build
if ($LASTEXITCODE -ne 0) { throw "Frontend build failed with exit code $LASTEXITCODE" }

Write-Host "[2/4] Building Rust workspace (release)..." -ForegroundColor Cyan
cargo build --workspace --release
if ($LASTEXITCODE -ne 0) { throw "Workspace release build failed with exit code $LASTEXITCODE" }

Write-Host "[3/4] Building control-center (release, custom-protocol)..." -ForegroundColor Cyan
cargo build -p control-center --release --features tauri/custom-protocol
if ($LASTEXITCODE -ne 0) { throw "control-center custom-protocol build failed with exit code $LASTEXITCODE" }

Write-Host "[4/4] Checking for Inno Setup 6 (ISCC.exe)..." -ForegroundColor Cyan
$IsccPath = $null
$Cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($Cmd) {
    $IsccPath = $Cmd.Source
} else {
    $Candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    )
    foreach ($C in $Candidates) {
        if (Test-Path $C) {
            $IsccPath = $C
            break
        }
    }
}

if ($IsccPath) {
    New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot "dist-release") | Out-Null
    Write-Host "Compiling installer with $IsccPath..." -ForegroundColor Green
    & $IsccPath (Join-Path $RepoRoot "installer\Substrata.iss")
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
    Write-Host "Installer built successfully in dist-release/." -ForegroundColor Green
} else {
    Write-Warning "ISCC.exe (Inno Setup 6) not found. Skipping installer compilation."
}
