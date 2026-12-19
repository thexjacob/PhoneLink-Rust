<p align="center">
  <img src="docs/assets/icon.png" width="128" height="128" alt="PhoneLink Rust Icon" />
</p>

<h1 align="center">PhoneLink Rust</h1>

<p align="center">
  <strong>Ultra-lightweight native Rust replacement for Windows Phone Link — with an Android Wi-Fi Companion app and a WinRust Start Menu side-pane mod.</strong>
</p>

<p align="center">
  <a href="https://thexjacob.github.io/PhoneLink-Rust/">Live Project Page</a> •
  <a href="https://github.com/thexjacob/PhoneLink-Rust/releases/latest/download/PhoneLink-Rust-Setup-v1.3.0.exe">Download Windows Installer v1.3.0 (.exe)</a> •
  <a href="https://github.com/thexjacob/PhoneLink-Rust/releases/latest/download/PhoneLink-Companion-v1.3.0.apk">Download Android APK v1.3.0 (.apk)</a> •
  <a href="#ram-usage-vs-windows-phone-link">RAM Benchmark</a>
</p>

<p align="center">
  <img src="docs/assets/screenshot-messages.jpg" width="88%" alt="PhoneLink Rust Messages with Categories and 1-Click 2FA Copy" />
</p>
<p align="center">
  <img src="docs/assets/screenshot-notifications.jpg" width="43%" alt="PhoneLink Rust Notifications with Pin, Reply, and 2FA Copy" />
  <img src="docs/assets/screenshot-settings-qr.jpg" width="43%" alt="PhoneLink Rust Settings and Pubkey-Pinned Pairing QR Code" />
</p>
<p align="center">
  <img src="docs/assets/screenshot-camera.jpg" width="43%" alt="PhoneLink Rust Camera Link Virtual Webcam" />
  <img src="docs/assets/screenshot-pane.jpg" width="43%" alt="PhoneLink Rust WinRust Start Menu Side Pane" />
</p>

---

## Quick Download & Install

1. **Windows PC:** Download and run [**PhoneLink-Rust-Setup-v1.3.0.exe**](https://github.com/thexjacob/PhoneLink-Rust/releases/latest/download/PhoneLink-Rust-Setup-v1.3.0.exe) (~1.5 MB, no admin required). It installs `phonelink-rust.exe`, registers the `PhoneLink Rust Camera` Virtual Webcam, creates Start Menu & Desktop shortcuts, enables the theme-synced WinRust Start Menu side pane, and launches automatically.
2. **Android Phone:** Download and install [**PhoneLink-Companion-v1.3.0.apk**](https://github.com/thexjacob/PhoneLink-Rust/releases/latest/download/PhoneLink-Companion-v1.3.0.apk), grant SMS / Calls / Contacts / Photos / Camera & Notification access, and scan the **Pubkey-Pinned QR Code** in PC Settings (or use 1-click 6-digit **SAS approval**) to connect automatically with ECDH P-256 + AES-256-GCM encryption whenever both devices share Wi-Fi.

---

## RAM Usage vs. Windows Phone Link

Measured side-by-side on Windows 11 with both apps actively connected and syncing:

| App / Process | Working Set | Private RAM |
|---|---:|---:|
| `PhoneExperienceHost` (Windows Phone Link) | `345.5 MB` | `255.0 MB` |
| `CrossDeviceService` | `174.1 MB` | `60.9 MB` |
| `CrossDeviceResume` | `40.0 MB` | `30.7 MB` |
| **Windows Phone Link Total** | **`559.6 MB`** | **`346.7 MB`** |
| `phonelink-rust.exe` (Desktop App) | `19.8 MB` | `4.0 MB` |
| `phonelink-rust.exe --winrust-pane` (Start Menu Side Pane) | `12.6 MB` | `2.5 MB` |
| **PhoneLink Rust Total (Both Running)** | **`32.4 MB`** | **`6.5 MB`** |

- **~17× less Working Set RAM combined** (`32.4 MB` vs `559.6 MB`) — or **~28× less** for the desktop app alone (`19.8 MB`)
- **~53× less Private RAM combined** (`6.5 MB` vs `346.7 MB`) — or **~87× less** for the desktop app alone (`4.0 MB`)
- **Single `1.0 MB` (`1,000 KB`) native Windows executable** (with 3-column UI, Camera Link, pure-Rust QR encoder, and ECDH P-256 + AES-256-GCM encryption) — no WebView2, no Electron, no XAML/WinUI bloat, crisp Per-Monitor HiDPI V2 rendering.

---

## Features

- **3-Column Frosted-Glass Desktop UI:** Clean left sidebar (phone status, 2×3 quick control tiles, badge-counted navigation, and a live Now Playing media widget), middle master list, and right detail pane — built with pure Win32 + GDI+ and Per-Monitor HiDPI V2 rendering.
- **2×3 Quick Device Controls & Now Playing:** Toggle **Do Not Disturb**, cycle **Ringer** (`Sound` / `Vibrate` / `Silent`), **Find Phone**, **Send PC Clipboard**, **Send Files**, capture **ADB Screenshots**, and control phone media playback (`⏮ ⏯ ⏭`).
- **Automatic Same-Wi-Fi Auto-Discovery:** PC broadcasts a lightweight UDP beacon (`41716`); the Android Companion app discovers your PC automatically and syncs over LAN (`41717`) with zero manual IP configuration and zero cloud accounts.
- **Full SMS + MMS/RCS Conversations with Categories & 1-Click 2FA Copy:** Filter conversations by **`All`**, **`Personal`** (hides robo-texts & shortcodes), **`Codes`** (2FA/OTP), and **`Promo`**, plus an optional **"Hide Old Unnamed Messages (>30d)"** toggle. Security codes automatically surface a 1-click **`Copy <code>`** pill (excluded from Windows `Win+V` clipboard history & cloud sync), and live Google Messages RCS notifications fold straight into Messages.
- **Notifications (Detail, Pin, Dismiss, 2FA Copy & Inline Reply):** Expand notifications in a dedicated detail view, pin important alerts, copy detected 2FA codes in 1 click, clear all, dismiss on phone, or send inline replies directly to supported apps.
- **Calls, Dialpad & Contacts:** Browse call history grouped per contact (with red Missed highlights & duration), open a built-in numeric dialpad, and browse/search your phone's Contacts directory.
- **System Tray, Native Windows Popups & Single-Instance Focus:** Optional minimize-to-tray on close with a quick right-click tray menu (*Open*, *Send PC Clipboard*, *Find Phone*, *Camera Link*, *Quit*), native Windows notification popups for incoming phone alerts and files, and automatic single-instance window focus.
- **Two-Way Auto Clipboard Sync & Android Share Sheet:** Automatically sync copied text between PC and Android (with Settings toggle & echo suppression), and share any URL, text, photo, or file from any Android app straight to your PC via **"Send to PC (PhoneLink)"** (opens links in your PC browser or saves files to `Downloads\PhoneLink`).
- **Full-Res Photos Lightbox, Copy & Save:** Automatically syncs recent phone camera thumbnails into a 4-column grid; click any photo to fetch the full-resolution image over encrypted Wi-Fi, copy directly to the Windows image clipboard (`Ctrl+V` into Discord/apps), or save to `Downloads\PhoneLink`.
- **Camera Link (Windows Virtual Webcam):** Stream your Android phone's Back or Front camera over Wi-Fi as a native DirectShow webcam (`PhoneLink Rust Camera` for Discord, Zoom, Chrome, Teams, OBS) plus a local `http://127.0.0.1:41717/camera.mjpeg` stream — with automatic device-orientation rotation, manual 90° rotation, flashlight toggle, and instant snapshots.
- **End-to-End LAN Security (ECDH P-256 + Pubkey-Pinned QR / SAS + AES-256-GCM):**
  - **Zero-Oracle Pairing:** Ephemeral **ECDH P-256** + **HKDF-SHA256** pairing via a pubkey-pinned QR code (128-bit SHA-256 public-key fingerprint verified out-of-band) or 1-click **6-digit SAS approval** on PC — keys rotate on every pairing and never travel in cleartext.
  - **Replay & Direction Protection:** Separate HKDF-derived keys (`phone->pc`, `pc->phone`, `beacon`), AES-256-GCM AAD (`direction|endpoint|seq`), request-nonce-bound `/sync` responses, and a 64-slot sliding replay window on both sides.
  - **Hardware / OS Key Protection & Hardening:** Windows DPAPI (`CryptProtectData`) protects `pair.key` and `local.token`; Android wraps the master key in **hardware-backed `AndroidKeyStore`**; UDP beacons sign IP + host + timestamp; received files receive Mark-of-the-Web (`Zone.Identifier`); password-manager clipboard entries and copied 2FA codes are excluded from sync/history; and `/state`, `/cmd`, and `/camera.mjpeg` require a per-user DPAPI bearer token.
- **WinRust Start Menu Side-Pane Mod:** Includes `--winrust-pane` mode + a WinRust mod (`%APPDATA%\WinRust\mods\phonelink-pane.txt`) and logon Scheduled Task (`PhoneLinkRustPane`) that snaps a theme-synced companion pane (with quick tiles, `Clear All` notifications, and inline media controls) directly beside WinRust's Start Menu whenever Start opens.

---

## Security & Privacy

- **Zero Accounts, Zero Logins:** No Microsoft account, no Google account, and no cloud sign-in required.
- **Strictly Local — Zero Telemetry or External Servers:** Neither the Windows app nor the Android Companion sends data anywhere on the internet. All SMS, calls, notifications, contacts, photos, files, clipboard items, and camera frames travel **strictly between your paired PC and your paired phone** over your local Wi-Fi network.
- **AES-256-GCM End-to-End Encryption:** Every `/sync`, `/photo`, `/camera_frame`, and `/file` payload is encrypted and authenticated with AES-256-GCM (`bcrypt.dll` on Windows ↔ `javax.crypto` on Android) using a CSPRNG-generated 256-bit key and fresh 96-bit nonces.
- **One-Time 6-Digit Pairing PIN & Beacon Pinning:** Rate-limited, auto-expiring 6-digit PIN verified in constant time. Once paired, Android pins your PC's unique ID and ignores all other UDP beacons on shared or public Wi-Fi.
- **Strict Localhost Isolation & Sanitization:** Local-only routes (`/state`, `/cmd`, `/camera.mjpeg`) reject all non-`127.0.0.1` traffic and validate the `Host` header against DNS rebinding; incoming Android filenames strip all path separators.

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
