$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Push-Location $Root
try {
    Write-Host "==> Building release binaries (ams-term & ams-term-mcp)..."
    cargo build --release --workspace
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

    $DistDir = Join-Path $Root "dist"
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

    $IsccPaths = @(
        "${env:LOCALAPPDATA}\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe"
    )
    $Iscc = $IsccPaths | Where-Object { Test-Path $_ } | Select-Object -First 1

    if (-not $Iscc) {
        $cmd = Get-Command iscc -ErrorAction SilentlyContinue
        if ($cmd) { $Iscc = $cmd.Source }
    }

    if (-not $Iscc) {
        Write-Host "==> Inno Setup 6 not found, installing via winget..."
        winget install -e --id JRSoftware.InnoSetup --scope user --silent --accept-source-agreements --accept-package-agreements
        $Iscc = $IsccPaths | Where-Object { Test-Path $_ } | Select-Object -First 1
    }

    if (-not $Iscc) {
        throw "ISCC.exe (Inno Setup 6) not found after installation attempt."
    }

    Write-Host "==> Compiling installer with $Iscc..."
    & $Iscc (Join-Path $Root "installer\ams-term.iss")
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }

    $OutExe = Join-Path $DistDir "ams-term-setup-0.4.11-x64.exe"
    if (Test-Path $OutExe) {
        $SizeMB = [math]::Round((Get-Item $OutExe).Length / 1MB, 2)
        Write-Host "==> Built installer: $OutExe ($SizeMB MB)"
    } else {
        throw "Expected installer not found at $OutExe"
    }
}
finally {
    Pop-Location
}
