$ErrorActionPreference = "Stop"

if (-not (Test-Path ".env")) {
    Copy-Item ".env.example" ".env"
    Write-Host "[vergil] Created .env from .env.example"
}

Write-Host "[vergil] 1/3 Starting PostgreSQL 16 (WSL Docker Compose)..."
wsl docker compose up -d --wait postgres
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Write-Host "[vergil] 2/3 Starting Rust backend-server (native Windows)..."
$backendProc = Start-Process -FilePath "cargo" `
    -ArgumentList "run", "-p", "backend-server" `
    -PassThru -NoNewWindow

try {
    Write-Host "[vergil] Waiting for http://127.0.0.1:8080/api/v1/health/ready ..."
    $ready = $false
    for ($i = 0; $i -lt 90; $i++) {
        if ($backendProc.HasExited) {
            throw "backend-server exited prematurely with code $($backendProc.ExitCode)"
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
        Write-Warning "[vergil] Backend did not report READY within 90s; launching Tauri Desktop anyway."
    } else {
        Write-Host "[vergil] Backend READY (PostgreSQL connected)."
    }

    Write-Host "[vergil] 3/3 Launching Tauri v2 Desktop App..."
    pnpm --filter @vergil/desktop tauri dev
} finally {
    if ($null -ne $backendProc -and -not $backendProc.HasExited) {
        Write-Host "[vergil] Stopping backend-server (PID $($backendProc.Id))..."
        Stop-Process -Id $backendProc.Id -Force -ErrorAction SilentlyContinue
    }
}
