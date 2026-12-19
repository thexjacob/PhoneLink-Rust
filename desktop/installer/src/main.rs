#![windows_subsystem = "windows"]

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr;

use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const APP_BYTES: &[u8] = include_bytes!("../../target/release/phonelink-rust.exe");
const VCAM_BYTES: &[u8] = include_bytes!("../../vcam/phonelink-vcam.dll");
const ICO_BYTES: &[u8] = include_bytes!("../../assets/phonelink-rust.ico");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn msg_box(title: &str, text: &str, flags: u32) {
    let t = wide(title);
    let m = wide(text);
    unsafe {
        MessageBoxW(ptr::null_mut(), m.as_ptr(), t.as_ptr(), flags);
    }
}

fn run_ps(script: &str) {
    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

fn install() -> Result<PathBuf, String> {
    let local = std::env::var("LOCALAPPDATA").map_err(|_| "LOCALAPPDATA not set".to_string())?;
    let appdata = std::env::var("APPDATA").map_err(|_| "APPDATA not set".to_string())?;

    let install_dir = PathBuf::from(&local).join(r"Programs\PhoneLink Rust");
    let target_exe = install_dir.join("phonelink-rust.exe");

    // Stop any running instance so we can overwrite cleanly
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "phonelink-rust.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    std::thread::sleep(std::time::Duration::from_millis(250));

    fs::create_dir_all(&install_dir).map_err(|e| format!("Failed to create install folder: {e}"))?;
    fs::write(&target_exe, APP_BYTES).map_err(|e| format!("Failed to write phonelink-rust.exe: {e}"))?;
    let target_ico = install_dir.join("phonelink-rust.ico");
    let _ = fs::write(&target_ico, ICO_BYTES);
    let target_vcam = install_dir.join("phonelink-vcam.dll");
    if fs::write(&target_vcam, VCAM_BYTES).is_ok() {
        let _ = Command::new("regsvr32.exe")
            .args(["/s", &target_vcam.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    // Write WinRust Start Menu side-pane mod
    let mod_dir = PathBuf::from(&appdata).join(r"WinRust\mods");
    let _ = fs::create_dir_all(&mod_dir);
    let mod_content = format!(
        "# PhoneLink Rust — Start Menu companion side pane\r\nstartup PhoneLink Pane = \"{exe}\" --winrust-pane\r\nhotkey Win+Shift+P = \"{exe}\"\r\ncommand PhoneLink = \"{exe}\"\r\n",
        exe = target_exe.display()
    );
    let _ = fs::write(mod_dir.join("phonelink-pane.txt"), mod_content);

    // Create Start Menu & Desktop shortcuts + register logon task for side pane + launch both
    let exe_str = target_exe.to_string_lossy().replace('\'', "''");
    let dir_str = install_dir.to_string_lossy().replace('\'', "''");
    let ps = format!(
        r#"
$wsh = New-Object -ComObject WScript.Shell
foreach ($p in @(
    (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\PhoneLink Rust.lnk"),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) "PhoneLink Rust.lnk")
)) {{
    $lnk = $wsh.CreateShortcut($p)
    $lnk.TargetPath = '{exe}'
    $lnk.WorkingDirectory = '{dir}'
    $lnk.IconLocation = '{exe},0'
    $lnk.Description = 'Ultra-lightweight Rust Phone Link (Wi-Fi + ADB)'
    $lnk.Save()
}}
try {{
    $act = New-ScheduledTaskAction -Execute '{exe}' -Argument '--winrust-pane' -WorkingDirectory '{dir}'
    $trg = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
    $cfg = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
    Register-ScheduledTask -TaskName 'PhoneLinkRustPane' -Action $act -Trigger $trg -Settings $cfg -Force | Out-Null
    Start-ScheduledTask -TaskName 'PhoneLinkRustPane'
}} catch {{
    Start-Process -FilePath '{exe}' -ArgumentList '--winrust-pane'
}}
Start-Process -FilePath '{exe}'
"#,
        exe = exe_str,
        dir = dir_str
    );
    run_ps(&ps);

    Ok(install_dir)
}

fn main() {
    match install() {
        Ok(dir) => {
            msg_box(
                "PhoneLink Rust Installed",
                &format!(
                    "PhoneLink Rust has been installed to:\n{}\n\n• Start Menu & Desktop shortcuts created\n• WinRust Start Menu side pane enabled\n• PhoneLink Rust is now running\n\nInstall the Android APK on your phone on the same Wi-Fi network to auto-connect!",
                    dir.display()
                ),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        Err(e) => {
            msg_box(
                "PhoneLink Rust Setup Error",
                &format!("Installation failed:\n{e}"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}
