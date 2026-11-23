$ErrorActionPreference = "Stop"

if (-not (Test-Path ".env")) {
    Copy-Item ".env.example" ".env"
    Write-Host "[vergil] Created .env from .env.example"
}

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Write-Host "[vergil] 1/4 Building Rust backend-server (native Windows)..."
cargo build -p backend-server
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

$hasWindowsDocker = $null -ne (Get-Command docker -ErrorAction SilentlyContinue)
$wslKeepAlive = $null
if (-not $hasWindowsDocker) {
    Write-Host "[vergil] 2/4 Keeping WSL2 awake and starting PostgreSQL 16..."
    # WSL2 auto-suspends ~8s after the last wsl.exe process exits when Docker Desktop is not used.
    # Holding a lightweight keepalive process guarantees PostgreSQL stays reachable on 127.0.0.1:5432.
    $wslKeepAlive = Start-Process -FilePath "wsl" -ArgumentList "sleep", "infinity" -PassThru -WindowStyle Hidden
} else {
    Write-Host "[vergil] 2/4 Starting PostgreSQL 16..."
}
$backendProc = $null

try {
    if ($hasWindowsDocker) {
        docker compose up -d --wait postgres
    } else {
        wsl docker compose up -d --wait postgres
    }
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }

    Write-Host "[vergil] 3/4 Starting backend-server..."
    $backendExe = Join-Path (Get-Location) "target\debug\backend-server.exe"
    $backendProc = Start-Process -FilePath $backendExe -PassThru -NoNewWindow

    Write-Host "[vergil] Waiting for http://127.0.0.1:8080/api/v1/health/ready ..."
    $ready = $false
    for ($i = 0; $i -lt 30; $i++) {
        if ($backendProc.HasExited) {
            $backendProc.Refresh()
            throw "backend-server exited prematurely (exit code: $($backendProc.ExitCode)). Check log output above."
        }
        try {
            $resp = Invoke-RestMethod -Uri "http://127.0.0.1:8080/api/v1/health/ready" -TimeoutSec 2
            if ($resp.status -eq "READY") {
                $ready = $true
                break
            }
        } catch {
            Start-Sleep -Seconds 1
        }
    }

    if (-not $ready) {
        Write-Warning "[vergil] Backend did not report READY within 30s; launching Tauri Desktop anyway."
    } else {
        Write-Host "[vergil] Backend READY (PostgreSQL connected)."
    }

    Write-Host "[vergil] 4/4 Launching Tauri v2 Desktop App..."
    pnpm --filter @vergil/desktop tauri dev
} finally {
    if ($null -ne $backendProc -and -not $backendProc.HasExited) {
        Write-Host "[vergil] Stopping backend-server (PID $($backendProc.Id))..."
        Stop-Process -Id $backendProc.Id -Force -ErrorAction SilentlyContinue
    }
    if ($null -ne $wslKeepAlive -and -not $wslKeepAlive.HasExited) {
        Stop-Process -Id $wslKeepAlive.Id -Force -ErrorAction SilentlyContinue
    }
}
