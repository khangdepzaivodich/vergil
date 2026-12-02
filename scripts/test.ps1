[CmdletBinding()]
param(
    [switch]$SkipLint,
    [switch]$SkipBuild,
    [switch]$RustOnly,
    [switch]$UiOnly,
    [switch]$DesktopOnly,
    [switch]$LiveSmoke,
    [string]$BackendUrl = "http://127.0.0.1:8080"
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$results = New-Object System.Collections.Generic.List[object]
$hasFailures = $false

function Invoke-Step {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][scriptblock]$Action
    )

    Write-Host ""
    Write-Host "========================================" -ForegroundColor Cyan
    Write-Host "[vergil-test] $Name" -ForegroundColor Cyan
    Write-Host "========================================" -ForegroundColor Cyan

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $status = "PASS"
    $errMsg = ""
    try {
        $global:LASTEXITCODE = 0
        & $Action
        if ($LASTEXITCODE -ne 0) {
            throw "Command exited with code $LASTEXITCODE"
        }
    } catch {
        $status = "FAIL"
        $errMsg = $_.Exception.Message
        $script:hasFailures = $true
        Write-Host "[FAIL] $Name - $errMsg" -ForegroundColor Red
    } finally {
        $sw.Stop()
    }

    $results.Add([PSCustomObject]@{
        Step        = $Name
        Status      = $status
        DurationSec = [Math]::Round($sw.Elapsed.TotalSeconds, 2)
    }) | Out-Null

    if ($status -eq "PASS") {
        Write-Host "[PASS] $Name ($([Math]::Round($sw.Elapsed.TotalSeconds, 2))s)" -ForegroundColor Green
    }
}

function Invoke-JsonScan {
    param(
        [Parameter(Mandatory = $true)][string]$Url,
        [Parameter(Mandatory = $true)][hashtable]$Payload
    )

    $json = $Payload | ConvertTo-Json -Depth 6
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    return Invoke-RestMethod `
        -Method Post `
        -Uri "$Url/api/v1/scans" `
        -ContentType "application/json; charset=utf-8" `
        -Body $bytes `
        -TimeoutSec 20
}

$anySubset = $RustOnly -or $UiOnly -or $DesktopOnly -or $LiveSmoke
$runRust = $RustOnly -or (-not $anySubset)
$runUi = $UiOnly -or (-not $anySubset)
$runDesktop = $DesktopOnly -or (-not $anySubset)
$runLive = [bool]$LiveSmoke

Push-Location $repoRoot
try {
    # Configure F:\momo\rust toolchain automatically if present and CARGO_HOME is unset.
    if (Test-Path "F:\momo\rust\.cargo\bin\cargo.exe") {
        if ([string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
            $env:CARGO_HOME = "F:\momo\rust\.cargo"
        }
        if ([string]::IsNullOrWhiteSpace($env:RUSTUP_HOME)) {
            $env:RUSTUP_HOME = "F:\momo\rust\.rustup"
        }
        if ($env:PATH -notlike "*F:\momo\rust\.cargo\bin*") {
            $env:PATH = "F:\momo\rust\.cargo\bin;$env:PATH"
        }
    } elseif (Test-Path "$env:USERPROFILE\.cargo\bin\cargo.exe") {
        if ($env:PATH -notlike "*$env:USERPROFILE\.cargo\bin*") {
            $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
        }
    }

    if ($runRust) {
        if (-not $SkipLint) {
            Invoke-Step "Backend Rust: cargo fmt --all -- --check" {
                cargo fmt --all -- --check
            }
            Invoke-Step "Backend Rust: cargo clippy --workspace --all-targets -- -D warnings" {
                cargo clippy --workspace --all-targets -- -D warnings
            }
        }
        Invoke-Step "Backend Rust: cargo test --workspace" {
            cargo test --workspace
        }
    }

    if ($runUi) {
        if (-not $SkipLint) {
            Invoke-Step "TypeScript & Desktop UI: pnpm run lint" {
                pnpm run lint
            }
            Invoke-Step "TypeScript & Desktop UI: pnpm run typecheck" {
                pnpm run typecheck
            }
        }
        Invoke-Step "TypeScript & Desktop UI: pnpm run test" {
            pnpm run test
        }
        if (-not $SkipBuild) {
            Invoke-Step "TypeScript & Desktop UI: pnpm run build:ui" {
                pnpm run build:ui
            }
        }
    }

    if ($runDesktop) {
        $distDir = Join-Path $repoRoot "apps\desktop\dist"
        if (-not (Test-Path $distDir)) {
            New-Item -ItemType Directory -Force -Path $distDir | Out-Null
        }

        $desktopDir = Join-Path $repoRoot "apps\desktop\src-tauri"
        Push-Location $desktopDir
        try {
            if (-not $SkipLint) {
                Invoke-Step "Desktop Tauri: cargo fmt --check" {
                    cargo fmt --check
                }
                Invoke-Step "Desktop Tauri: cargo clippy --all-targets -- -D warnings" {
                    cargo clippy --all-targets -- -D warnings
                }
            }
            Invoke-Step "Desktop Tauri: cargo test" {
                cargo test
            }
        } finally {
            Pop-Location
        }
    }

    if ($runLive) {
        $trimmedBackend = $BackendUrl.TrimEnd("/")

        Invoke-Step "Live Smoke: health/live check ($trimmedBackend)" {
            $health = Invoke-RestMethod -Uri "$trimmedBackend/api/v1/health/live" -TimeoutSec 3
            if ($health.status -notin @("OK", "ALIVE")) {
                throw "Expected health/live status OK or ALIVE, got: $($health | ConvertTo-Json -Compress)"
            }
        }

        Invoke-Step "Live Smoke: safe site (chongluadao.vn -> LOW)" {
            $res = Invoke-JsonScan -Url $trimmedBackend -Payload @{
                channel = "WEB_URL"
                input   = @{
                    type      = "URL"
                    url       = "https://chongluadao.vn/"
                    pageTitle = "Chong Lua Dao - Bao ve ban than"
                }
            }
            if ($res.riskLevel -ne "LOW") {
                throw "Expected LOW for chongluadao.vn, got $($res.riskLevel) ($($res.riskScore)/100)"
            }
        }

        Invoke-Step "Live Smoke: official lottery lookup (xoso.com.vn -> LOW)" {
            $res = Invoke-JsonScan -Url $trimmedBackend -Payload @{
                channel = "WEB_URL"
                input   = @{
                    type      = "URL"
                    url       = "https://xoso.com.vn/"
                    pageTitle = "Ket qua xo so kien thiet 3 mien"
                }
            }
            if ($res.riskLevel -ne "LOW") {
                throw "Expected LOW for xoso.com.vn, got $($res.riskLevel) ($($res.riskScore)/100)"
            }
        }

        Invoke-Step "Live Smoke: cracked game/software site (khogamevh.com -> MEDIUM/HIGH)" {
            $res = Invoke-JsonScan -Url $trimmedBackend -Payload @{
                channel = "WEB_URL"
                input   = @{
                    type          = "URL"
                    url           = "https://khogamevh.com/"
                    pageTitle     = "KhoGameVH - Tai game Viet Hoa Full Crack Repack"
                    extractedText = "Chia se game Viet hoa ban Full Crack, Repack, Keygen, Activator mien phi, huong dan tat antivirus."
                }
            }
            if ($res.riskLevel -notin @("MEDIUM", "HIGH")) {
                throw "Expected MEDIUM or HIGH for khogamevh.com crack excerpt, got $($res.riskLevel) ($($res.riskScore)/100)"
            }
        }

        Invoke-Step "Live Smoke: CHAT_IMAGE VietQR EMVCo context (channel accuracy)" {
            $res = Invoke-JsonScan -Url $trimmedBackend -Payload @{
                channel = "CHAT_IMAGE"
                input   = @{
                    type      = "CHAT"
                    text      = "00020101021138570010A00000072701270006970436"
                    sourceApp = "Zalo"
                }
            }
            if ($res.channel -ne "CHAT_IMAGE") {
                throw "Expected channel CHAT_IMAGE, got $($res.channel)"
            }
            $combined = "$($res.headlineVi) $($res.explanationVi)".ToLowerInvariant()
            if ($combined.Contains("trang web")) {
                throw "CHAT_IMAGE explanation unexpectedly mentioned 'trang web': $combined"
            }
        }
    }
} finally {
    Pop-Location
}

Write-Host ""
Write-Host "================ TEST SUMMARY ================" -ForegroundColor Cyan
$results | Format-Table -AutoSize

if ($hasFailures) {
    exit 1
}
exit 0
