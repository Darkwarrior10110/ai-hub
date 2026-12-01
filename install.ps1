# Preserve clean error handling
$ErrorActionPreference = "Stop"

# Capture all arguments without CmdletBinding parameter collisions (e.g. -p matching -PipelineVariable)
$InstallerArgs = $args

# Configure console encoding for UTF-8 cyberpunk terminal rendering
try {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
} catch {
    # Non-fatal if redirected or console host restricts modification
}

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path

# 1. Architecture Check
$rawArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ($rawArch -ne "AMD64" -and $rawArch -ne "ARM64" -and $rawArch -ne "x86_64") {
    [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] Unsupported architecture detected: $rawArch. AI-Hub requires Windows x86_64 or compatible.")
    exit 1
}

# 2. Check PowerShell Prerequisites
if ($PSVersionTable.PSVersion.Major -lt 5) {
    [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] PowerShell 5.1 or newer is required. Current version: $($PSVersionTable.PSVersion)")
    exit 1
}

# 3. Locate Packaged Installer
$distDir = Join-Path $ScriptDir "dist\windows"
$distPath = Join-Path $distDir "ai-hub-installer.exe"
$targetReleasePath = Join-Path $ScriptDir "apps\desktop\src-tauri\target\release\ai-hub-installer.exe"
$targetDebugPath = Join-Path $ScriptDir "apps\desktop\src-tauri\target\debug\ai-hub-installer.exe"

$exePath = $null
if (Test-Path -LiteralPath $distPath) {
    # Prioritize exact frozen release candidate - never overwrite during testing
    $exePath = $distPath
} elseif (Test-Path -LiteralPath $targetReleasePath) {
    $exePath = $targetReleasePath
} elseif (Test-Path -LiteralPath $targetDebugPath) {
    $exePath = $targetDebugPath
} else {
    # Fallback: Build from local source if cargo is available
    $cargoCmd = Get-Command "cargo" -ErrorAction SilentlyContinue
    if (-not $cargoCmd -and (Test-Path "C:\Users\HP\.cargo\bin\cargo.exe")) {
        $env:PATH = "$env:PATH;C:\Users\HP\.cargo\bin"
        $cargoCmd = Get-Command "cargo" -ErrorAction SilentlyContinue
    }

    $cargoManifest = Join-Path $ScriptDir "apps\desktop\src-tauri\Cargo.toml"
    if ($cargoCmd -and (Test-Path -LiteralPath $cargoManifest)) {
        Write-Host "[AI-HUB BOOTSTRAP] Packaged installer not found. Compiling installer from local source..." -ForegroundColor Cyan
        & cargo build --release --bin ai-hub-installer --manifest-path $cargoManifest -j 1
        if ($LASTEXITCODE -ne 0) {
            [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] Compilation failed with exit code $LASTEXITCODE.")
            exit $LASTEXITCODE
        }
        if (Test-Path -LiteralPath $targetReleasePath) {
            try {
                if (-not (Test-Path -LiteralPath $distDir)) {
                    New-Item -ItemType Directory -Force -Path $distDir | Out-Null
                }
                Copy-Item -LiteralPath $targetReleasePath -Destination $distPath -Force
                $exePath = $distPath
            } catch {
                $exePath = $targetReleasePath
            }
        }
    }
}

if (-not $exePath -or -not (Test-Path -LiteralPath $exePath)) {
    [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] AI-Hub installer executable could not be located. Looked in: $distPath")
    exit 1
}

# 4. Binary Integrity Check (valid PE executable header 'MZ')
$fileItem = Get-Item -LiteralPath $exePath
if ($fileItem.Length -lt 1024) {
    [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] Installer binary is corrupt or truncated (size: $($fileItem.Length) bytes).")
    exit 1
}

try {
    $fileStream = [System.IO.File]::OpenRead($exePath)
    $magicBuffer = New-Object byte[] 2
    $bytesRead = $fileStream.Read($magicBuffer, 0, 2)
    $fileStream.Close()
    if ($bytesRead -lt 2 -or $magicBuffer[0] -ne 0x4D -or $magicBuffer[1] -ne 0x5A) {
        [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] Installer binary failed PE header verification (expected 'MZ').")
        exit 1
    }
} catch {
    [Console]::Error.WriteLine("[AI-HUB BOOTSTRAP] Could not read installer binary header: $_")
    exit 1
}

# 5. Execute Rust CLI with argument forwarding (no Invoke-Expression, propagate exit code)
if ($null -ne $InstallerArgs -and $InstallerArgs.Count -gt 0) {
    & $exePath @InstallerArgs
} else {
    & $exePath
}

exit $LASTEXITCODE
