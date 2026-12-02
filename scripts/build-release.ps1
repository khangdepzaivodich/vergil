param(
    [string]$BackendUrl = "",
    [switch]$IncludeBackend,
    [switch]$NoBundle
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

# Su dung Rust toolchain tren o F: neu ton tai
$RustRoot = Resolve-Path (Join-Path $RepoRoot "..\rust") -ErrorAction SilentlyContinue
if ($RustRoot) {
    $CargoBin = Join-Path $RustRoot.Path ".cargo\bin"
    if (Test-Path $CargoBin) {
        $env:CARGO_HOME = Join-Path $RustRoot.Path ".cargo"
        $env:RUSTUP_HOME = Join-Path $RustRoot.Path ".rustup"
        $env:PATH = "$CargoBin;$env:PATH"
    }
}

if ($BackendUrl.Trim().Length -gt 0) {
    $normalized = $BackendUrl.Trim().TrimEnd("/")
    $env:VITE_API_BASE_URL = $normalized
    $env:VERGIL_DEFAULT_BACKEND_URL = $normalized
    Write-Host "[vergil] Nhung backend URL mac dinh: $normalized"
} else {
    Write-Host "[vergil] Dung backend URL mac dinh: http://127.0.0.1:8080"
}

Write-Host "[vergil] 1/2 Dang dong goi Vergil Desktop (.exe)..."
if ($NoBundle) {
    pnpm --filter @vergil/desktop exec tauri build --no-bundle
} else {
    pnpm --filter @vergil/desktop exec tauri build
}
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

if ($IncludeBackend) {
    Write-Host "[vergil] Dang build backend-server.exe (release)..."
    cargo build --release -p backend-server
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
}

$OutDir = Join-Path $RepoRoot "dist-release"
if (-not (Test-Path $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir | Out-Null
}

function Copy-ReleaseBinary {
    param(
        [Parameter(Mandatory = $true)][string]$SourcePath,
        [Parameter(Mandatory = $true)][string]$DestinationDir
    )
    if (-not (Test-Path $SourcePath)) { return }
    $fileName = Split-Path -Leaf $SourcePath
    $destPath = Join-Path $DestinationDir $fileName
    try {
        Copy-Item -Force -Path $SourcePath -Destination $destPath -ErrorAction Stop
    } catch {
        Write-Warning "[vergil] Khong the ghi de '$destPath' vi tep dang duoc mo ($($_.Exception.Message)). Hay dong ung dung cu va chay lai neu can cap nhat ban portable."
    }
}

$DesktopExe = Join-Path $RepoRoot "apps\desktop\src-tauri\target\release\vergil-desktop.exe"
Copy-ReleaseBinary -SourcePath $DesktopExe -DestinationDir $OutDir

$NsisDir = Join-Path $RepoRoot "apps\desktop\src-tauri\target\release\bundle\nsis"
if (Test-Path $NsisDir) {
    Get-ChildItem -Path $NsisDir -Filter "*.exe" | ForEach-Object {
        Copy-ReleaseBinary -SourcePath $_.FullName -DestinationDir $OutDir
    }
}

if ($IncludeBackend) {
    $BackendExe = Join-Path $RepoRoot "target\release\backend-server.exe"
    Copy-ReleaseBinary -SourcePath $BackendExe -DestinationDir $OutDir
}

Write-Host "[vergil] 2/2 Tao SHA256SUMS.txt..."
$GeneratedFiles = Get-ChildItem -Path $OutDir -Filter "*.exe" | Sort-Object Name
if ($GeneratedFiles.Count -eq 0) {
    throw "Khong tim thay file .exe nao trong $OutDir sau khi build."
}

$Checksums = foreach ($f in $GeneratedFiles) {
    $hash = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $($f.Name)"
}
Set-Content -Path (Join-Path $OutDir "SHA256SUMS.txt") -Value $Checksums -Encoding UTF8

Write-Host "`n=== Dong goi hoan tat tai $OutDir ===" -ForegroundColor Green
foreach ($f in $GeneratedFiles) {
    $sizeMb = [Math]::Round($f.Length / 1MB, 2)
    Write-Host ("  - {0} ({1} MB)" -f $f.Name, $sizeMb)
}
