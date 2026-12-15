# Installs rustyfiles (and DirectLook, its Quick Look companion) for the current user (no admin rights needed):
#   - from a release zip: uses rustyfiles.exe and directlook.exe next to this script
#   - from the source tree: builds the release binaries first (unless -NoBuild)
#   - copies both to %LOCALAPPDATA%\Programs\rustyfiles
#   - creates a Start Menu shortcut (and a desktop shortcut with -Desktop)
#   - -Default: also makes it the default file manager (folders and Win+E open in rustyfiles;
#     same HKCU keys as Settings > Advanced, undone there or by -Uninstall)
# Uninstall: install.ps1 -Uninstall
param(
    [switch]$NoBuild,
    [switch]$FromGitHub,
    [switch]$Relaunch,
    [string]$OpenArg = "",
    [switch]$SilentBackground,
    [switch]$Desktop,
    [switch]$Default,
    [switch]$Media,
    [switch]$Uninstall
)
$classes = "HKCU:\Software\Classes"
$winE = "$classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}"
$fmKeys = @("$classes\Folder\shell\open", "$classes\Folder\shell\explore", $winE)
# zip (CompressedFolder) / 7z, rar, tar… (ArchiveFolder) verbs: older versions pointed them here
$archiveKeys = @("$classes\CompressedFolder\shell\open", "$classes\ArchiveFolder\shell\open")
$dlImageExts = @('.jpg', '.jpeg', '.jfif', '.jpe', '.png', '.apng', '.gif', '.webp', '.bmp', '.ico', '.tif', '.tiff', '.heic', '.heif', '.avif', '.svg', '.psd', '.jxl', '.tga', '.qoi', '.dng', '.cr2', '.cr3', '.nef', '.arw', '.raf', '.orf', '.rw2')
$dlVideoExts = @('.mp4', '.m4v', '.mov', '.mkv', '.webm', '.avi', '.wmv', '.flv', '.mpeg', '.mpg', '.ts', '.m2ts', '.mts', '.mxf', '.3gp', '.ogv')
function Set-Verb($key, $command) {
    New-Item -Path $key -Force | Out-Null
    Set-ItemProperty -Path $key -Name "(default)" -Value $command
    Set-ItemProperty -Path $key -Name "DelegateExecute" -Value ""
}
$ErrorActionPreference = "Stop"
$scriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { "" }
$root = if ($scriptDir) { Split-Path $scriptDir -Parent } else { "" }
$dest = Join-Path $env:LOCALAPPDATA "Programs\rustyfiles"
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\rustyfiles.lnk"
$desktopLnk = Join-Path ([Environment]::GetFolderPath("Desktop")) "rustyfiles.lnk"
$githubZipUrl = "https://github.com/luanlengoc1991-art/rustyfiles/releases/latest/download/rustyfiles-win-x64.zip"
$tempExtractDir = $null

if ($Uninstall) {
    Get-Process rustyfiles, directlook -ErrorAction SilentlyContinue | Stop-Process
    Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "DirectLook" -ErrorAction SilentlyContinue
    Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "RustyFilesAutoUpdate" -ErrorAction SilentlyContinue
    try { $null = & schtasks.exe /Delete /TN "RustyFilesAutoUpdate" /F 2>$null } catch {}
    # default file manager: only our own overrides (folders must keep opening after uninstall)
    $open = (Get-ItemProperty "$classes\Folder\shell\open\command" -ErrorAction SilentlyContinue).'(default)'
    if ($open -like "*rustyfiles*") { $fmKeys | ForEach-Object { Remove-Item $_ -Recurse -Force -ErrorAction SilentlyContinue } }
    foreach ($k in $archiveKeys) {
        if ((Get-ItemProperty "$k\command" -ErrorAction SilentlyContinue).'(default)' -like "*rustyfiles*") {
            Remove-Item $k -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    # "opens archives" app registration (Default apps / Open with), made by the app itself
    Remove-Item "$classes\rustyfiles.Archive" -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($e in '.zip', '.7z', '.rar', '.tar', '.tgz', '.txz', '.tzst', '.tbz2', '.tbz') {
        Remove-ItemProperty "$classes\$e\OpenWithProgids" -Name "rustyfiles.Archive" -ErrorAction SilentlyContinue
    }
    Remove-Item "HKCU:\Software\rustyfiles" -Recurse -Force -ErrorAction SilentlyContinue
    Remove-ItemProperty "HKCU:\Software\RegisteredApplications" -Name "rustyfiles" -ErrorAction SilentlyContinue
    # DirectLook image/video registration (Default apps / Open with)
    Remove-Item "$classes\DirectLook.Image", "$classes\DirectLook.Video" -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($e in $dlImageExts) {
        Remove-ItemProperty "$classes\$e\OpenWithProgids" -Name "DirectLook.Image" -ErrorAction SilentlyContinue
    }
    foreach ($e in $dlVideoExts) {
        Remove-ItemProperty "$classes\$e\OpenWithProgids" -Name "DirectLook.Video" -ErrorAction SilentlyContinue
    }
    Remove-Item "HKCU:\Software\DirectLook" -Recurse -Force -ErrorAction SilentlyContinue
    Remove-ItemProperty "HKCU:\Software\RegisteredApplications" -Name "DirectLook" -ErrorAction SilentlyContinue
    # Open/Save dialogs: Windows' own come back (only our registrations go)
    foreach ($c in '{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}', '{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}') {
        if ((Get-ItemProperty "$classes\CLSID\$c\InprocServer32" -ErrorAction SilentlyContinue).'(default)' -like "*rustyfiles_dialog.dll") {
            Remove-Item "$classes\CLSID\$c" -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Remove-Item $startMenu, $desktopLnk -ErrorAction SilentlyContinue
    Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "rustyfiles was removed. Settings stay in %APPDATA%\rustyfiles; delete that folder to remove them too."
    return
}

# a release zip has the programs next to this script; otherwise download prebuilt release from GitHub when requested or when cargo is unavailable
$zip = $scriptDir -and (Test-Path (Join-Path $scriptDir "rustyfiles.exe")) -and (Test-Path (Join-Path $scriptDir "directlook.exe"))
$hasCargo = [bool](Get-Command cargo -ErrorAction SilentlyContinue)
$localBuilt = $root -and (Test-Path (Join-Path $root "target\release\rustyfiles.exe")) -and (Test-Path (Join-Path $root "target\release\directlook.exe"))
if ($zip) {
    $exe = Join-Path $scriptDir "rustyfiles.exe"
    $dlExe = Join-Path $scriptDir "directlook.exe"
    $dll = Join-Path $scriptDir "rustyfiles_dialog.dll"
    $guard = Join-Path $scriptDir "rustyfiles-shellguard.exe"
} elseif ($FromGitHub -or (-not $scriptDir) -or (-not $NoBuild -and -not $hasCargo) -or ($NoBuild -and -not $localBuilt)) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $tempExtractDir = Join-Path $env:TEMP ("rustyfiles-gh-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory $tempExtractDir -Force | Out-Null
    $zipFile = Join-Path $tempExtractDir "rustyfiles-win-x64.zip"
    Write-Host "Downloading latest prebuilt rustyfiles from GitHub Releases..."
    Invoke-WebRequest -Uri $githubZipUrl -OutFile $zipFile -UseBasicParsing
    Expand-Archive -LiteralPath $zipFile -DestinationPath $tempExtractDir -Force
    $exe = Join-Path $tempExtractDir "rustyfiles.exe"
    $dlExe = Join-Path $tempExtractDir "directlook.exe"
    $dll = Join-Path $tempExtractDir "rustyfiles_dialog.dll"
    $guard = Join-Path $tempExtractDir "rustyfiles-shellguard.exe"
} else {
    if (-not $NoBuild) {
        Push-Location $root
        cargo build --release -p rf-app -p rf-dialog -p rf-shellguard
        if ($LASTEXITCODE -ne 0) { Pop-Location; throw "The build failed." }
        Pop-Location
    }
    $exe = Join-Path $root "target\release\rustyfiles.exe"
    $dlExe = Join-Path $root "target\release\directlook.exe"
    $dll = Join-Path $root "target\release\rustyfiles_dialog.dll"
    # (the Dock hides Windows' taskbar through it, and gives it back if the Dock stops: issue 445)
    $guard = Join-Path $root "target\release\rustyfiles-shellguard.exe"
}
foreach ($e in @($exe, $dlExe, $dll)) { if (-not (Test-Path $e)) { throw "Not found: $e (build with: cargo build --release -p rf-app -p rf-dialog -p rf-shellguard)" } }

New-Item -ItemType Directory $dest -Force | Out-Null
$running = @(Get-Process rustyfiles, directlook -ErrorAction SilentlyContinue)
$running | Stop-Process -Force -ErrorAction SilentlyContinue
# Stop-Process doesn't wait: the exe stays locked until the process is really gone
$running | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
for ($try = 1; ; $try++) {
    try { Copy-Item $exe, $dlExe $dest -Force -ErrorAction Stop; break }
    catch {
        if ($try -ge 10) { throw }
        Start-Sleep -Milliseconds 500
    }
}
# the taskbar guard (a release zip of an older version may not have it)
if (Test-Path $guard) {
    try { Copy-Item $guard $dest -Force -ErrorAction Stop }
    catch { Write-Warning "rustyfiles-shellguard.exe was not replaced (in use?): $_" }
} else { Write-Warning "rustyfiles-shellguard.exe not found: without it the Dock cannot hide Windows' taskbar" }
# The dialog DLL may be loaded in running apps (when Open/Save dialogs are on): a loaded DLL
# can't be overwritten but can be renamed. Apps keep the old one; new dialogs load the new.
Get-ChildItem $dest -Filter "rustyfiles_dialog.old-*.dll" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
$dllDest = Join-Path $dest "rustyfiles_dialog.dll"
try { Copy-Item $dll $dllDest -Force -ErrorAction Stop }
catch {
    Rename-Item $dllDest ("rustyfiles_dialog.old-{0}.dll" -f [DateTime]::Now.Ticks) -ErrorAction Stop
    Copy-Item $dll $dllDest -Force -ErrorAction Stop
}

# Windows caches an exe's display name; drop ours so a new FileDescription shows up
$mui = "HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache"
foreach ($n in 'rustyfiles.exe', 'directlook.exe') {
    foreach ($v in 'FriendlyAppName', 'ApplicationCompany') {
        Remove-ItemProperty $mui -Name "$(Join-Path $dest $n).$v" -ErrorAction SilentlyContinue
    }
}

function Set-ShortcutAppId([string]$lnkPath, [string]$appId) {
    if (-not ("RfShortcutAppId" -as [type])) {
        Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
public static class RfShortcutAppId {
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    struct PROPERTYKEY { public Guid fmtid; public uint pid; }
    [StructLayout(LayoutKind.Explicit, Size = 24)]
    struct PROPVARIANT {
        [FieldOffset(0)] public ushort vt;
        [FieldOffset(8)] public IntPtr pwszVal;
    }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        int GetCount(out uint cProps);
        int GetAt(uint iProp, out PROPERTYKEY pkey);
        int GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
        int SetValue(ref PROPERTYKEY key, ref PROPVARIANT pv);
        int Commit();
    }
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class ShellLink {}
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern void SHChangeNotify(int wEventId, uint uFlags, string dwItem1, IntPtr dwItem2);
    public static void Set(string path, string appId) {
        var link = new ShellLink();
        var file = (IPersistFile)link;
        file.Load(path, 2); // STGM_READWRITE
        var store = (IPropertyStore)link;
        var key = new PROPERTYKEY { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 };
        var pv = new PROPVARIANT { vt = 31, pwszVal = Marshal.StringToCoTaskMemUni(appId) }; // VT_LPWSTR
        try {
            Marshal.ThrowExceptionForHR(store.SetValue(ref key, ref pv));
            Marshal.ThrowExceptionForHR(store.Commit());
        } finally {
            Marshal.FreeCoTaskMem(pv.pwszVal);
        }
        file.Save(path, true);
        Marshal.ReleaseComObject(link);
        SHChangeNotify(0x00002000, 0x0005, path, IntPtr.Zero);
    }
    public static void NotifyAssocChanged() {
        SHChangeNotify(0x08000000, 0x0000, null, IntPtr.Zero);
    }
}
"@
    }
    [RfShortcutAppId]::Set($lnkPath, $appId)
}

$appId = "velopack.rustyfiles"
$taskbarLnk = Join-Path $env:APPDATA "Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\rustyfiles.lnk"
$shell = New-Object -ComObject WScript.Shell
foreach ($lnkPath in @($startMenu) + $(if ($Desktop) { @($desktopLnk) } else { @() })) {
    $lnk = $shell.CreateShortcut($lnkPath)
    $lnk.TargetPath = Join-Path $dest "rustyfiles.exe"
    $lnk.WorkingDirectory = $dest
    $lnk.Description = "rustyfiles - a fast file manager"
    $lnk.Save()
    Set-ShortcutAppId $lnkPath $appId
}
if (Test-Path $taskbarLnk) {
    $lnk = $shell.CreateShortcut($taskbarLnk)
    $lnk.TargetPath = Join-Path $dest "rustyfiles.exe"
    $lnk.WorkingDirectory = $dest
    $lnk.Description = "rustyfiles - a fast file manager"
    $lnk.Save()
    Set-ShortcutAppId $taskbarLnk $appId
}
if ($Default) {
    $app = Join-Path $dest "rustyfiles.exe"
    # back up whatever per-user folder verbs exist before overwriting them (once)
    $backup = Join-Path $dest "klasor-acma-yedek.reg"
    $open = (Get-ItemProperty "$classes\Folder\shell\open\command" -ErrorAction SilentlyContinue).'(default)'
    if ((Test-Path "$classes\Folder\shell") -and $open -notlike "*rustyfiles*" -and -not (Test-Path $backup)) {
        reg.exe export "HKCU\Software\Classes\Folder\shell" $backup /y | Out-Null
        Write-Host "Your previous folder settings were backed up to $backup"
    }
    Set-Verb "$classes\Folder\shell\open\command" "`"$app`" `"%1`""
    Set-Verb "$classes\Folder\shell\explore\command" "`"$app`" `"%1`""
    Set-Verb "$winE\shell\opennewwindow\command" "`"$app`""
    # Windows' own archive handlers stay Explorer's (pointing them here merged "File Explorer"
    # and rustyfiles into one "Open with" entry); archives: Settings → Default apps → rustyfiles
    foreach ($k in $archiveKeys) {
        if ((Get-ItemProperty "$k\command" -ErrorAction SilentlyContinue).'(default)' -like "*rustyfiles*") {
            Remove-Item $k -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Write-Host "Folders and Win+E now open in rustyfiles. To undo: Settings > Advanced, or install.ps1 -Uninstall."
}
if ($Media -or $Default) {
    $dlApp = Join-Path $dest "directlook.exe"
    foreach ($entry in @(
        @{ ProgId = "DirectLook.Image"; Desc = "DirectLook Image Viewer"; Icon = "%SystemRoot%\System32\imageres.dll,-72"; Exts = $dlImageExts },
        @{ ProgId = "DirectLook.Video"; Desc = "DirectLook Video Player"; Icon = "%SystemRoot%\System32\imageres.dll,-23"; Exts = $dlVideoExts }
    )) {
        $progKey = "$classes\$($entry.ProgId)"
        New-Item -Path "$progKey\DefaultIcon" -Force | Out-Null
        New-Item -Path "$progKey\Application" -Force | Out-Null
        New-Item -Path "$progKey\shell\open\command" -Force | Out-Null
        Set-ItemProperty -Path $progKey -Name "(default)" -Value $entry.Desc
        New-ItemProperty -Path "$progKey\DefaultIcon" -Name "(default)" -Value $entry.Icon -PropertyType ExpandString -Force | Out-Null
        Set-ItemProperty -Path "$progKey\Application" -Name "ApplicationName" -Value "DirectLook"
        Set-ItemProperty -Path "$progKey\Application" -Name "ApplicationCompany" -Value "rustyfiles"
        Set-ItemProperty -Path "$progKey\Application" -Name "ApplicationIcon" -Value "`"$dlApp`",0"
        Set-ItemProperty -Path "$progKey\shell\open\command" -Name "(default)" -Value "`"$dlApp`" `"%1`""
        foreach ($e in $entry.Exts) {
            New-Item -Path "$classes\$e\OpenWithProgids" -Force | Out-Null
            New-ItemProperty -Path "$classes\$e\OpenWithProgids" -Name $entry.ProgId -Value "" -PropertyType String -Force | Out-Null
        }
    }
    $cap = "HKCU:\Software\DirectLook\Capabilities"
    New-Item -Path "$cap\FileAssociations" -Force | Out-Null
    Set-ItemProperty -Path $cap -Name "ApplicationName" -Value "DirectLook"
    Set-ItemProperty -Path $cap -Name "ApplicationDescription" -Value "Ultra-fast image viewer and GPU hardware video player for rustyfiles"
    foreach ($e in $dlImageExts) {
        Set-ItemProperty -Path "$cap\FileAssociations" -Name $e -Value "DirectLook.Image"
    }
    foreach ($e in $dlVideoExts) {
        Set-ItemProperty -Path "$cap\FileAssociations" -Name $e -Value "DirectLook.Video"
    }
    New-Item -Path "HKCU:\Software\RegisteredApplications" -Force | Out-Null
    Set-ItemProperty -Path "HKCU:\Software\RegisteredApplications" -Name "DirectLook" -Value "Software\DirectLook\Capabilities"
    [RfShortcutAppId]::NotifyAssocChanged()
    Write-Host "DirectLook registered for images and videos (Open with / Settings > Default apps > DirectLook)."
}
# Repair any legacy DirectLook.Image / DirectLook.Video DefaultIcon still pointing to directlook.exe,0
$dlAppPath = Join-Path $dest "directlook.exe"
$iconRepaired = $false
foreach ($fix in @(
    @{ ProgId = "DirectLook.Image"; Icon = "%SystemRoot%\System32\imageres.dll,-72"; Needle = "imageres.dll,-72" },
    @{ ProgId = "DirectLook.Video"; Icon = "%SystemRoot%\System32\imageres.dll,-23"; Needle = "imageres.dll,-23" }
)) {
    $pk = "$classes\$($fix.ProgId)"
    if (Test-Path $pk) {
        $curIcon = (Get-ItemProperty "$pk\DefaultIcon" -ErrorAction SilentlyContinue).'(default)'
        if (-not $curIcon -or $curIcon -notlike "*$($fix.Needle)*") {
            New-Item -Path "$pk\DefaultIcon" -Force | Out-Null
            New-ItemProperty -Path "$pk\DefaultIcon" -Name "(default)" -Value $fix.Icon -PropertyType ExpandString -Force | Out-Null
            $iconRepaired = $true
        }
        New-Item -Path "$pk\Application" -Force | Out-Null
        Set-ItemProperty -Path "$pk\Application" -Name "ApplicationName" -Value "DirectLook"
        Set-ItemProperty -Path "$pk\Application" -Name "ApplicationCompany" -Value "rustyfiles"
        Set-ItemProperty -Path "$pk\Application" -Name "ApplicationIcon" -Value "`"$dlAppPath`",0"
    }
}
if ($iconRepaired) {
    [RfShortcutAppId]::NotifyAssocChanged()
}
# Install silent background auto-updater (at Windows sign-in + hourly Scheduled Task, zero admin rights, zero console flash)
$updaterSrc = if ($scriptDir -and (Test-Path (Join-Path $scriptDir "auto-update.ps1"))) {
    Join-Path $scriptDir "auto-update.ps1"
} elseif ($tempExtractDir -and (Test-Path (Join-Path $tempExtractDir "auto-update.ps1"))) {
    Join-Path $tempExtractDir "auto-update.ps1"
} elseif ($root -and (Test-Path (Join-Path $root "scripts\auto-update.ps1"))) {
    Join-Path $root "scripts\auto-update.ps1"
} else { $null }
if ($updaterSrc) {
    $updaterDest = Join-Path $dest "auto-update.ps1"
    if ($updaterSrc -ne $updaterDest) {
        Copy-Item $updaterSrc $updaterDest -Force -ErrorAction SilentlyContinue
    }
    $vbsDest = Join-Path $dest "auto-update.vbs"
    $vbsContent = 'CreateObject("WScript.Shell").Run "powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File """ & Left(WScript.ScriptFullName, InStrRev(WScript.ScriptFullName, "\")) & "auto-update.ps1""", 0, False'
    Set-Content -LiteralPath $vbsDest -Value $vbsContent -Encoding ASCII -Force -ErrorAction SilentlyContinue
    $wscriptCmd = "wscript.exe //B //Nologo `"$vbsDest`""
    New-Item -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Force | Out-Null
    Set-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "RustyFilesAutoUpdate" -Value $wscriptCmd -ErrorAction SilentlyContinue
    try {
        $null = & schtasks.exe /Create /F /SC HOURLY /MO 1 /TN "RustyFilesAutoUpdate" /TR $wscriptCmd 2>$null
    } catch {}
}

# DirectLook was stopped for the copy: start it again (Space on the desktop and in Explorer
# needs it running; otherwise it only comes back at the next sign-in or rustyfiles launch)
$autostart = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue).DirectLook
if ($autostart -or ($running | Where-Object { $_.ProcessName -eq "directlook" })) {
    Start-Process -FilePath (Join-Path $dest "directlook.exe") -ArgumentList "--background"
    Write-Host "DirectLook was restarted."
}
if ($Relaunch -or (-not $SilentBackground -and ($running | Where-Object { $_.ProcessName -eq "rustyfiles" }))) {
    if ($OpenArg) {
        Start-Process -FilePath (Join-Path $dest "rustyfiles.exe") -ArgumentList @($OpenArg)
    } else {
        Start-Process -FilePath (Join-Path $dest "rustyfiles.exe")
    }
    Write-Host "rustyfiles was restarted."
} elseif ($SilentBackground -and ($running | Where-Object { $_.ProcessName -eq "rustyfiles" })) {
    Start-Process -FilePath (Join-Path $dest "rustyfiles.exe") -ArgumentList "--background"
}
if ($tempExtractDir -and (Test-Path $tempExtractDir)) {
    Remove-Item $tempExtractDir -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "Installed to $dest (rustyfiles.exe and directlook.exe)."
Write-Host "Start it from the Start menu: rustyfiles. Press Space on a file for DirectLook."
