# Silent background auto-updater for rustyfiles (runs at Windows sign-in and hourly via Scheduled Task).
# Checks https://github.com/luanlengoc1991-art/rustyfiles/releases/latest:
# - If rustyfiles is already on the latest version: exits in <200ms with 0 downloads.
# - If a newer release exists and no rustyfiles window is open: updates binaries silently in place.
# - If a newer release exists while a rustyfiles window is open: stages into %LOCALAPPDATA%\rustyfiles\pending-update
#   so rustyfiles' in-app updater (or next launch) applies it seamlessly while preserving open tabs.
$ErrorActionPreference = "Stop"

function Parse-CoreVersion([string]$raw) {
    if (-not $raw) { return $null }
    $clean = $raw.Trim().TrimStart('v').Split(@('-', '+', ' '))[0]
    $ver = $null
    if ([Version]::TryParse($clean, [ref]$ver)) { return $ver }
    return $null
}

$mutex = $null
$hasHandle = $false
try {
    $mutex = New-Object System.Threading.Mutex($false, "Local\RustyFilesAutoUpdaterMutex")
    try { $hasHandle = $mutex.WaitOne(0, $false) }
    catch [System.Threading.AbandonedMutexException] { $hasHandle = $true }
    if (-not $hasHandle) { exit 0 }

    $dest = Join-Path $env:LOCALAPPDATA "Programs\rustyfiles"
    $exePath = Join-Path $dest "rustyfiles.exe"
    if (-not (Test-Path $exePath)) { exit 0 }

    # Respect auto_update = false if user explicitly disabled automatic updates in %APPDATA%\rustyfiles\settings.toml
    $settingsToml = Join-Path $env:APPDATA "rustyfiles\settings.toml"
    if (Test-Path $settingsToml) {
        $rawSettings = Get-Content $settingsToml -Raw -ErrorAction SilentlyContinue
        if ($rawSettings -match '(?m)^\s*auto_update\s*=\s*false\b') { exit 0 }
    }

    $curVer = Parse-CoreVersion ((Get-Item $exePath).VersionInfo.ProductVersion)
    if (-not $curVer) { exit 0 }

    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::Tls12
    $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/luanlengoc1991-art/rustyfiles/releases/latest" `
        -Headers @{ "User-Agent" = "rustyfiles-autoupdater/$curVer"; "Accept" = "application/vnd.github+json" } `
        -TimeoutSec 15
    if (-not $rel -or $rel.draft -or $rel.prerelease) { exit 0 }

    $latestStr = ([string]$rel.tag_name).Trim().TrimStart('v')
    $latestVer = Parse-CoreVersion $latestStr
    if (-not $latestVer -or $latestVer -le $curVer) { exit 0 }

    $asset = @($rel.assets) | Where-Object { $_.name -eq "rustyfiles-win-x64.zip" } | Select-Object -First 1
    if (-not $asset -or -not $asset.browser_download_url) { exit 0 }

    $pendingRoot = Join-Path $env:LOCALAPPDATA "rustyfiles\pending-update"
    $extracted = Join-Path $pendingRoot "extracted"
    $verFile = Join-Path $pendingRoot "version.txt"

    $alreadyStaged = $false
    if ((Test-Path $verFile) -and (Test-Path (Join-Path $extracted "rustyfiles.exe")) -and (Test-Path (Join-Path $extracted "install.ps1"))) {
        $stagedVer = Parse-CoreVersion (Get-Content $verFile -Raw -ErrorAction SilentlyContinue)
        if ($stagedVer -and $stagedVer -eq $latestVer) { $alreadyStaged = $true }
    }

    if (-not $alreadyStaged) {
        if (Test-Path $pendingRoot) { Remove-Item $pendingRoot -Recurse -Force -ErrorAction SilentlyContinue }
        New-Item -ItemType Directory -Path $extracted -Force | Out-Null
        $zipFile = Join-Path $pendingRoot "rustyfiles-win-x64.zip"
        Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $zipFile -UseBasicParsing -TimeoutSec 300
        Expand-Archive -LiteralPath $zipFile -DestinationPath $extracted -Force
        Remove-Item $zipFile -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path (Join-Path $extracted "rustyfiles.exe")) -or -not (Test-Path (Join-Path $extracted "install.ps1"))) {
            Remove-Item $pendingRoot -Recurse -Force -ErrorAction SilentlyContinue
            exit 0
        }
        Set-Content -LiteralPath $verFile -Value $latestStr -Encoding UTF8 -NoNewline
    }

    # If no visible rustyfiles window is open right now, apply immediately in the background without popping a window
    $procs = @(Get-Process rustyfiles -ErrorAction SilentlyContinue)
    $hasVisibleWindow = ($procs | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero }).Count -gt 0
    if (-not $hasVisibleWindow) {
        $installScript = Join-Path $extracted "install.ps1"
        & powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File $installScript -SilentBackground | Out-Null
        Remove-Item $pendingRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
} catch {
    # Silent background task: never surface console popups
} finally {
    if ($hasHandle -and $mutex) {
        try { $mutex.ReleaseMutex() } catch {}
    }
    if ($mutex) { $mutex.Dispose() }
}
