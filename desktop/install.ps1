$ErrorActionPreference = "Stop"

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\PhoneLink Rust"
$SourceExe  = Join-Path $PSScriptRoot "target\release\phonelink-rust.exe"
$TargetExe  = Join-Path $InstallDir "phonelink-rust.exe"

if (-not (Test-Path $SourceExe)) {
    throw "Release binary not found at $SourceExe"
}

Stop-Process -Name "phonelink-rust" -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 200

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Copy-Item -Path $SourceExe -Destination $TargetExe -Force

# Optional Virtual Webcam DLL (DirectShow: "PhoneLink Rust Camera")
$SourceVcam = Join-Path $PSScriptRoot "vcam\phonelink-vcam.dll"
$TargetVcam = Join-Path $InstallDir "phonelink-vcam.dll"
if (Test-Path $SourceVcam) {
    try {
        Copy-Item -Path $SourceVcam -Destination $TargetVcam -Force
        Start-Process "regsvr32.exe" -ArgumentList "/s `"$TargetVcam`"" -Wait -ErrorAction SilentlyContinue
    } catch { }
}

# 1. Start Menu & Desktop shortcuts
$SourceIco = Join-Path $PSScriptRoot "assets\phonelink-rust.ico"
$TargetIco = Join-Path $InstallDir "phonelink-rust.ico"
if (Test-Path $SourceIco) { Copy-Item -Path $SourceIco -Destination $TargetIco -Force }
$wsh = New-Object -ComObject WScript.Shell
foreach ($lnkPath in @(
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\PhoneLink Rust.lnk"),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) "PhoneLink Rust.lnk")
)) {
    $lnk = $wsh.CreateShortcut($lnkPath)
    $lnk.TargetPath = $TargetExe
    $lnk.WorkingDirectory = $InstallDir
    $lnk.IconLocation = if (Test-Path $TargetIco) { "$TargetIco,0" } else { "$TargetExe,0" }
    $lnk.Description = "Lightweight Rust Phone Link (Wi-Fi + ADB + Camera Link)"
    $lnk.Save()
}
Start-Process "ie4uinit.exe" -ArgumentList "-show" -ErrorAction SilentlyContinue

# 2. WinRust Mod (%APPDATA%\WinRust\mods\phonelink-pane.txt)
$modDir = Join-Path $env:APPDATA "WinRust\mods"
New-Item -ItemType Directory -Path $modDir -Force | Out-Null
$modFile = Join-Path $modDir "phonelink-pane.txt"
@"
# PhoneLink Rust — Start Menu companion side pane
startup PhoneLink Pane = "$TargetExe" --winrust-pane
hotkey Win+Shift+P = "$TargetExe"
command PhoneLink = "$TargetExe"
"@ | Set-Content -Path $modFile -Encoding UTF8

# 3. Auto-start side-pane daemon at logon via Scheduled Task & start immediately
$action = New-ScheduledTaskAction -Execute $TargetExe -Argument "--winrust-pane" -WorkingDirectory $InstallDir
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskName "PhoneLinkRustPane" -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName "PhoneLinkRustPane"

Write-Host "Installed PhoneLink Rust to $InstallDir"
Write-Host "Installed WinRust mod to $modFile"
