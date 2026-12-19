<p align="center">
  <img src="docs/assets/icon.jpg" width="128" height="128" alt="PhoneLink Rust Icon" />
</p>

<h1 align="center">PhoneLink Rust</h1>

<p align="center">
  <strong>Ultra-lightweight native Rust replacement for Windows Phone Link — with an Android Wi-Fi Companion app and a WinRust Start Menu side-pane mod.</strong>
</p>

<p align="center">
  <a href="https://thexjacob.github.io/PhoneLink-Rust/">Live Project Page</a> •
  <a href="#ram-usage-vs-windows-phone-link">RAM Benchmark</a> •
  <a href="#features">Features</a> •
  <a href="#building--installing">Install</a>
</p>

---

## RAM Usage vs. Windows Phone Link

Measured side-by-side on Windows 11 with both apps actively connected and syncing:

| App / Process | Working Set | Private RAM |
|---|---:|---:|
| `PhoneExperienceHost` (Windows Phone Link) | `345.5 MB` | `255.0 MB` |
| `CrossDeviceService` | `174.1 MB` | `60.9 MB` |
| `CrossDeviceResume` | `40.0 MB` | `30.7 MB` |
| **Windows Phone Link Total** | **`559.6 MB`** | **`346.7 MB`** |
| **PhoneLink Rust (`phonelink-rust.exe`)** | **`25.6 MB`** | **`5.4 MB`** |

- **~22× less Working Set RAM** (`25.6 MB` vs `559.6 MB`)
- **~64× less Private RAM** (`5.4 MB` vs `346.7 MB`)
- **Single ~530 KB native Windows executable** — no WebView2, no Electron, no XAML/WinUI bloat, crisp Per-Monitor HiDPI V2 rendering.

---

## Features

- **Automatic Same-Wi-Fi Auto-Discovery:** PC broadcasts a lightweight UDP beacon (`41716`); the Android Companion app discovers your PC automatically and syncs over LAN (`41717`) with zero manual IP configuration. Also supports USB/Wireless ADB fallback and KDE Connect LAN discovery.
- **Full SMS Conversations (Read & Send):** Split-pane Windows Phone Link-style layout with live message search, colorful contact avatars, full chronological incoming/outgoing chat bubbles with dynamic multi-line wrapping, and instant SMS replies right from your PC.
- **Calls & Dialer:** View recent call history (Incoming, Outgoing, Missed + duration) and place calls on your phone from your desktop.
- **Recent Photos Gallery:** Automatically syncs recent phone camera thumbnails over Wi-Fi into a clickable grid.
- **Live Notification Mirroring & Dismiss:** Mirror active Android notifications in real time and dismiss them directly on your phone.
- **Quick Actions:** Ring / Find My Phone, Send PC Clipboard to phone, Drag-and-Drop File Transfer straight to `/sdcard/Download/`, and ADB Phone Screenshot.
- **WinRust Start Menu Side-Pane Mod:** Includes `--winrust-pane` mode + a WinRust mod (`%APPDATA%\WinRust\mods\phonelink-pane.txt`) that snaps a matching dark-glass PhoneLink companion pane directly beside WinRust's Start Menu whenever Start opens (`WS_EX_NOACTIVATE` so clicking actions won't dismiss Start).

---

## Project Structure

- `desktop/` — Native Rust Win32 + GDI+ desktop app & WinRust Start Menu side pane (`phonelink-rust.exe`)
- `android/` — Android Jetpack Compose companion app (`PhoneLink Companion`)
- `docs/` — GitHub Pages site

---

## Building & Installing

### 1. Windows Desktop App + WinRust Mod
```powershell
cd desktop
cargo build --release
.\install.ps1
```
This installs `phonelink-rust.exe` to `%LOCALAPPDATA%\Programs\PhoneLink Rust`, adds Start Menu & Desktop shortcuts, and installs the WinRust Start Menu side-pane mod to `%APPDATA%\WinRust\mods\phonelink-pane.txt`.

Allow LAN ports `41716` (UDP) and `41717` (TCP) on Private networks in Windows Firewall so your phone can auto-connect over Wi-Fi.

### 2. Android Companion App
```powershell
cd android
.\gradlew.bat assembleDebug
adb install -r app\build\outputs\apk\debug\app-debug.apk
```
Open **PhoneLink Companion** on your Android phone, grant SMS / Calls / Contacts / Photos & Notification Mirroring access, and it will connect automatically whenever both devices are on the same Wi-Fi network.
